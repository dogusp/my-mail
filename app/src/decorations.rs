//! Whether the desktop can draw a window's title bar, for "Use the desktop's title bar" (DESIGN §3.1).
//!
//! On X11 the window manager does, and so do Windows and macOS. A Wayland compositor has to be asked.

#[cfg(unix)]
mod wayland;

/// Whether the desktop can draw title bars on `platform`, Qt's platform name.
pub(crate) fn offered(platform: &str) -> bool {
    #[cfg(unix)]
    if platform.starts_with("wayland") {
        return wayland::draws();
    }
    let _ = platform;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_but_wayland_always_draws_them() {
        for platform in ["xcb", "windows", "cocoa"] {
            assert!(offered(platform), "{platform}");
        }
    }
}
