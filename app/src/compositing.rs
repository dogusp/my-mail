//! Whether the window system composites, so the window can have see-through rounded corners
//! (DESIGN.md §3.1).
//!
//! Wayland always composites. On X11 a compositing manager announces itself by owning the
//! selection `_NET_WM_CM_S<screen>` (the freedesktop window manager specification); it can start
//! and stop at any time, so a thread follows the selection's owner with the `XFixes` extension and
//! reports every change. The connection is our own (x11rb, pure Rust), separate from Qt's, and
//! every round trip to the X server happens on that thread, never on the GUI thread.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use x11rb::connection::Connection as _;
use x11rb::errors::{ConnectError, ConnectionError, ReplyError, ReplyOrIdError};
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    Atom, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;

/// How a window system's compositing is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compositing {
    /// It always composites (Wayland), or has no corners to show through (offscreen).
    Always,
    /// X11: ask the X server and follow its answer ([`CompositingWatch`]).
    FollowX11,
}

/// How compositing is known on `platform`, Qt's platform name.
pub(crate) fn for_platform(platform: &str) -> Compositing {
    if platform == "xcb" {
        Compositing::FollowX11
    } else {
        Compositing::Always
    }
}

/// The X11 connection failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum X11Error {
    /// No X server to talk to.
    #[error("could not connect to the X server")]
    Connect(#[from] ConnectError),
    /// The connection broke.
    #[error("the X connection failed")]
    Connection(#[from] ConnectionError),
    /// The server refused a request.
    #[error("the X server refused a request")]
    Reply(#[from] ReplyError),
    /// The server refused a request or ran out of ids.
    #[error("the X server refused a request")]
    ReplyOrId(#[from] ReplyOrIdError),
}

/// What the watcher thread and its owner share.
#[derive(Default)]
struct Shared {
    /// Set by the owner when it is dropped.
    stop: bool,
    /// How to wake the thread from its wait, once it is connected.
    wake: Option<Wake>,
    /// Why the thread ended, when an X11 error ended it (its `Debug` form, for the tests).
    ended: Option<String>,
}

/// A client message to the thread's own window wakes it from waiting for X events.
struct Wake {
    connection: Arc<RustConnection>,
    window: Window,
    message: Atom,
}

impl Wake {
    fn send(&self) -> Result<(), X11Error> {
        let event = ClientMessageEvent::new(32, self.window, self.message, [0_u32; 5]);
        // With no event mask the event goes to the window's creator: the watcher's connection.
        self.connection
            .send_event(false, self.window, EventMask::NO_EVENT, event)?;
        self.connection.flush()?;
        Ok(())
    }
}

/// Follows X11 compositing on a thread of its own and reports through `on_change`: first the
/// current state, then every change. Dropping it stops the thread and waits for it.
pub(crate) struct CompositingWatch {
    shared: Arc<Mutex<Shared>>,
    thread: Option<JoinHandle<()>>,
}

impl CompositingWatch {
    /// Starts following compositing on `display` (`None`: `DISPLAY`). `on_change` is called on
    /// the watcher thread; when it returns `false` (its receiver is gone) the thread ends.
    ///
    /// `selection` is the selection to watch: `None` for the compositing manager's; tests use one
    /// of their own so that they never touch the real compositor.
    pub(crate) fn start(
        display: Option<String>,
        selection: Option<String>,
        on_change: impl FnMut(bool) -> bool + Send + 'static,
    ) -> io::Result<Self> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let thread_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("my-mail-x11".to_owned())
            .spawn(move || {
                let mut on_change = on_change;
                // `on_change` (and the receiver it holds) is dropped only after the error is kept,
                // so whoever sees the reports end can read why.
                if let Err(error) = follow(
                    display.as_deref(),
                    selection.as_deref(),
                    &thread_shared,
                    &mut on_change,
                ) {
                    tracing::debug!(%error, "stopped following X11 compositing");
                    thread_shared
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .ended = Some(format!("{error:?}"));
                }
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }
}

impl CompositingWatch {
    /// Why the thread ended, if an X11 error ended it.
    #[cfg(test)]
    fn ended(&self) -> Option<String> {
        self.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ended
            .clone()
    }
}

impl Drop for CompositingWatch {
    fn drop(&mut self) {
        {
            let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
            shared.stop = true;
            if let Some(wake) = &shared.wake
                && let Err(error) = wake.send()
            {
                // The connection is gone, so the thread has ended or is ending on its own.
                tracing::debug!(%error, "could not wake the X11 compositing thread");
            }
        }
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::warn!("the X11 compositing thread panicked");
        }
    }
}

/// The watcher thread: connects, reports the current state, then every change, until it is
/// stopped, `on_change` declines, or the connection ends.
fn follow(
    display: Option<&str>,
    selection: Option<&str>,
    shared: &Mutex<Shared>,
    mut on_change: impl FnMut(bool) -> bool,
) -> Result<(), X11Error> {
    let (connection, screen) = x11rb::connect(display)?;
    let connection = Arc::new(connection);
    let name = selection.map_or_else(|| format!("_NET_WM_CM_S{screen}"), str::to_owned);
    let selection = connection
        .intern_atom(false, name.as_bytes())?
        .reply()?
        .atom;
    let message = connection
        .intern_atom(false, b"_MY_MAIL_WAKE")?
        .reply()?
        .atom;
    let root = connection.setup().roots[screen].root;
    let window = connection.generate_id()?;
    connection
        .create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )?
        .check()?;
    connection.xfixes_query_version(5, 0)?.reply()?;
    connection
        .xfixes_select_selection_input(
            root,
            selection,
            SelectionEventMask::SET_SELECTION_OWNER
                | SelectionEventMask::SELECTION_WINDOW_DESTROY
                | SelectionEventMask::SELECTION_CLIENT_CLOSE,
        )?
        .check()?;

    {
        let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.stop {
            return Ok(());
        }
        shared.wake = Some(Wake {
            connection: Arc::clone(&connection),
            window,
            message,
        });
    }

    let owned = |connection: &RustConnection| -> Result<bool, X11Error> {
        let owner = connection.get_selection_owner(selection)?.reply()?.owner;
        Ok(owner != x11rb::NONE)
    };
    let mut last = owned(&connection)?;
    tracing::debug!(compositing = last, "X11 compositing");
    if !on_change(last) {
        return Ok(());
    }
    loop {
        match connection.wait_for_event()? {
            Event::ClientMessage(event) if event.window == window && event.type_ == message => {
                if shared.lock().unwrap_or_else(PoisonError::into_inner).stop {
                    return Ok(());
                }
            }
            Event::XfixesSelectionNotify(_) => {
                let now = owned(&connection)?;
                if now != last {
                    last = now;
                    tracing::debug!(compositing = now, "X11 compositing changed");
                    if !on_change(now) {
                        return Ok(());
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use x11rb::CURRENT_TIME;
    use x11rb::wrapper::ConnectionExt as _;

    use super::*;

    #[test]
    fn only_x11_is_asked() {
        assert_eq!(for_platform("xcb"), Compositing::FollowX11);
        for platform in ["wayland", "wayland-egl", "offscreen", "minimal", ""] {
            assert_eq!(for_platform(platform), Compositing::Always, "{platform}");
        }
    }

    /// Whether the live tests can run. Without `DISPLAY` they are skipped on a developer's
    /// machine, but on CI (`CI` set) a missing display is a failure: CI runs them under
    /// `xvfb-run`.
    fn live_display() -> bool {
        if std::env::var_os("DISPLAY").is_some() {
            return true;
        }
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must run the X11 tests with a display (xvfb-run)"
        );
        eprintln!("no DISPLAY: the live X11 checks did not run");
        false
    }

    /// The next report, or a failure naming the X11 error that ended the thread.
    fn next_report(rx: &mpsc::Receiver<bool>, watch: &CompositingWatch) -> bool {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(owned) => owned,
            Err(error) => panic!(
                "no report ({error:?}); the thread ended with {:?}",
                watch.ended()
            ),
        }
    }

    #[test]
    fn without_an_x_server_the_thread_ends_quietly_and_reports_nothing() {
        let (tx, rx) = mpsc::channel();
        // Display 4097: no server listens there.
        let watch = CompositingWatch::start(Some(":4097".to_owned()), None, move |now| {
            tx.send(now).is_ok()
        })
        .unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected),
            "the thread ended without a report"
        );
        assert!(
            watch.ended().is_some_and(|why| why.starts_with("Connect(")),
            "{:?}",
            watch.ended()
        );
        drop(watch);
    }

    #[test]
    fn dropping_wakes_the_thread_and_waits_for_it() {
        if !live_display() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let name = format!("_MY_MAIL_TEST_DROP_{}", std::process::id());
        let watch =
            CompositingWatch::start(None, Some(name), move |now| tx.send(now).is_ok()).unwrap();
        assert!(!next_report(&rx, &watch));
        let began = Instant::now();
        drop(watch);
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected),
            "the thread is gone"
        );
    }

    #[test]
    fn dropping_at_once_does_not_hang() {
        if !live_display() {
            return;
        }
        let name = format!("_MY_MAIL_TEST_EARLY_{}", std::process::id());
        let began = Instant::now();
        drop(CompositingWatch::start(None, Some(name), |_| true).unwrap());
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "{:?}",
            began.elapsed()
        );
    }

    #[test]
    fn a_receiver_that_is_gone_ends_the_thread() {
        if !live_display() {
            return;
        }
        let name = format!("_MY_MAIL_TEST_GONE_{}", std::process::id());
        let watch = CompositingWatch::start(None, Some(name), |_| false).unwrap();
        // The thread ended after its first report; dropping only joins it.
        let began = Instant::now();
        drop(watch);
        assert!(began.elapsed() < Duration::from_secs(2));
    }

    /// Follows a selection of the test's own while it takes and releases it.
    #[test]
    fn a_change_of_the_selection_owner_is_reported_live() {
        if !live_display() {
            return;
        }
        let name = format!("_MY_MAIL_TEST_CM_{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let watch = CompositingWatch::start(None, Some(name.clone()), move |owned| {
            tx.send(owned).is_ok()
        })
        .unwrap();
        assert!(!next_report(&rx, &watch), "nobody owns a fresh selection");

        let (connection, screen) = x11rb::connect(None).unwrap();
        let root = connection.setup().roots[screen].root;
        let window = connection.generate_id().unwrap();
        connection
            .create_window(
                0,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &CreateWindowAux::new(),
            )
            .unwrap();
        let atom = connection
            .intern_atom(false, name.as_bytes())
            .unwrap()
            .reply()
            .unwrap()
            .atom;

        connection
            .set_selection_owner(window, atom, CURRENT_TIME)
            .unwrap();
        connection.sync().unwrap();
        assert!(next_report(&rx, &watch));

        connection
            .set_selection_owner(x11rb::NONE, atom, CURRENT_TIME)
            .unwrap();
        connection.sync().unwrap();
        assert!(!next_report(&rx, &watch));

        // The owner's window going away also ends the ownership.
        connection
            .set_selection_owner(window, atom, CURRENT_TIME)
            .unwrap();
        connection.sync().unwrap();
        assert!(next_report(&rx, &watch));
        connection.destroy_window(window).unwrap();
        connection.sync().unwrap();
        assert!(!next_report(&rx, &watch));
        drop(watch);
    }
}
