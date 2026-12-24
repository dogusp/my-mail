//! Whether the desktop can draw a window's title bar, for "Use the desktop's title bar" (DESIGN §3.1).
//!
//! On X11 the window manager does, and so does Windows. A Wayland compositor has to be asked. On a Mac the title bar is the
//! system's anyway, and the switch is not offered (DESIGN §3.46).

#[cfg(unix)]
mod wayland;

/// Whether the desktop can draw title bars on `platform`, Qt's platform name.
pub(crate) fn offered(platform: &str) -> bool {
    #[cfg(unix)]
    if platform.starts_with("wayland") {
        return wayland::draws();
    }
    platform != "cocoa"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_manager_and_windows_always_draw_them() {
        for platform in ["xcb", "windows"] {
            assert!(offered(platform), "{platform}");
        }
        assert!(!offered("cocoa"), "it has one bar, which is both");
    }
}
