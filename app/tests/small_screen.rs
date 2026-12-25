//! The first window on a screen with less room than it would like (DESIGN §2.7), end to end on a desk of its own ([`desk`]), whose
//! screen has 1280 × 800 pixels: with a high scaling that is less than the window may be made small elsewhere.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use desk::Desk;

const SCREEN: (u16, u16) = (1280, 800);

#[test]
fn the_window_opens_no_larger_than_the_screen() {
    let Some(desk) = Desk::new() else { return };
    if desk.is_wayland() {
        eprintln!("skipped: Wayland tells nobody how large another program's window is");
        return;
    }
    for scale in ["1", "1.5", "2"] {
        let app = desk.app_scaled(scale);
        let size = app.keys.as_ref().unwrap().x11().size();
        assert_eq!(size, SCREEN, "scaled {scale} times");
        app.quit();
    }
}
