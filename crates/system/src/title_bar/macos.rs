//! The Mac's title bar.

// Qt hands a window over as the bare pointer of its view.
#![allow(unsafe_code)]

use objc2::rc::Retained;
use objc2_app_kit::{NSView, NSWindow, NSWindowButton, NSWindowStyleMask, NSWindowTitleVisibility};
use objc2_foundation::{NSUserDefaults, ns_string};

/// The window of `view`, an `NSView*` that lives.
fn window_of(view: isize) -> Option<Retained<NSWindow>> {
    // SAFETY: it is null or the living view of a window of Qt's, and this is the main thread, as every call from Qt's.
    unsafe { (view as *const NSView).as_ref() }?.window()
}

/// Where the last of the system's three buttons ends, from the window's left edge; 0 in full screen, where they leave.
#[must_use]
pub fn buttons_end(view: isize) -> f64 {
    let Some(window) = window_of(view) else {
        return 0.0;
    };
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return 0.0;
    }
    window
        .standardWindowButton(NSWindowButton::ZoomButton)
        .map_or(0.0, |button| {
            let place = button.convertRect_toView(button.bounds(), None);
            place.origin.x + place.size.width
        })
}

/// Whether the system writes the window's title into the title area. Hidden, it still names the window in the Window menu, in
/// Mission Control and for screen readers.
pub fn show_title(view: isize, shown: bool) {
    if let Some(window) = window_of(view) {
        window.setTitleVisibility(if shown {
            NSWindowTitleVisibility::Visible
        } else {
            NSWindowTitleVisibility::Hidden
        });
    }
}

/// Does what the user has set for a double click on a title bar (System Settings, Desktop & Dock).
pub fn double_clicked(view: isize) {
    let Some(window) = window_of(view) else {
        return;
    };
    let set =
        NSUserDefaults::standardUserDefaults().stringForKey(ns_string!("AppleActionOnDoubleClick"));
    match set.map(|set| set.to_string()).as_deref() {
        Some("None") => {}
        Some("Minimize") => window.performMiniaturize(None),
        // "Maximize", nothing set, and "Fill", which has no call of its own.
        _ => window.performZoom(None),
    }
}
