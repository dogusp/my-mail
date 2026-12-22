//! Bringing the window to the front on X11, after a click on a notification.
//!
//! A window manager lets a window take the focus when the user's last action was meant for it, and it
//! knows that by the action's time. The click was on the desktop, not in our window, so Qt has only
//! the time of the last key or click my-mail got itself, and the window would only blink in the
//! taskbar. The desktop gives the click's time in the notification's activation token, which on
//! X11 is a startup notification id: `…_TIME<milliseconds>`. `_NET_ACTIVE_WINDOW` (EWMH) takes it.
//! The connection is our own (x11rb), as in `compositing.rs`.

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt as _, EventMask, Window};

use crate::compositing::X11Error;

/// `_NET_ACTIVE_WINDOW`'s "source indication" of a normal application.
const APPLICATION: u32 = 1;

/// The X server's time of the click a startup notification id was made for.
pub(crate) fn click_time(token: &str) -> Option<u32> {
    let (_, time) = token.rsplit_once("_TIME")?;
    // 0 is "now" in X11, which says nothing of a click.
    time.parse().ok().filter(|time| *time != 0)
}

/// Asks the window manager of `display` (`None`: `DISPLAY`) to make `window` the active one,
/// because of what the user did at `time`.
pub(crate) fn activate(display: Option<&str>, window: Window, time: u32) -> Result<(), X11Error> {
    let (connection, screen) = x11rb::connect(display)?;
    let root = connection.setup().roots[screen].root;
    let message = connection
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")?
        .reply()?
        .atom;
    let event = ClientMessageEvent::new(32, window, message, [APPLICATION, time, 0, 0, 0]);
    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
    connection.send_event(false, root, mask, event)?.check()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_of_the_click() {
        for (token, time) in [
            (
                "plasmashell-1234-host-notification_TIME987654",
                Some(987_654),
            ),
            ("a_TIME1_TIME2", Some(2)),
            ("app_TIME4294967295", Some(u32::MAX)),
            // Not of this kind, or not a time.
            ("2f1c9a4e-7b1d-4c52-9f3e", None),
            ("", None),
            ("app_TIME", None),
            ("app_TIME0", None),
            ("app_TIME-1", None),
            ("app_TIME4294967296", None),
            ("app_TIME12x", None),
        ] {
            assert_eq!(click_time(token), time, "{token}");
        }
    }
}
