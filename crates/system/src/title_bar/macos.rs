//! The Mac's title bar.

// Qt hands a window over as the bare pointer of its view.
#![allow(unsafe_code)]

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSView, NSWindow, NSWindowButton, NSWindowStyleMask, NSWindowTitleVisibility};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSUserDefaults, ns_string};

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

/// Whether the system draws its title bar, with the title in it, or only its buttons. The title still names the window in the
/// Window menu, in Mission Control and for screen readers.
///
/// Qt has a flag for the bar's ground (`Qt::NoTitleBarBackgroundHint`), which does nothing on a Mac with an Intel processor: there
/// Apple's `BOOL` has 8 bits, and the flag is the 24th (qcocoawindow.mm, `setWindowFlags`, 6.12).
pub fn draw(view: isize, shown: bool) {
    let Some(window) = window_of(view) else {
        return;
    };
    window.setTitlebarAppearsTransparent(!shown);
    window.setTitleVisibility(if shown {
        NSWindowTitleVisibility::Visible
    } else {
        NSWindowTitleVisibility::Hidden
    });
}

/// How high the system's title bar is over an ordinary window: 28 on macOS 15, 32 on macOS 26. 0 on another thread than the
/// first.
#[must_use]
pub fn height() -> f64 {
    let Some(main) = MainThreadMarker::new() else {
        return 0.0;
    };
    let content = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 400.0));
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    let whole = NSWindow::frameRectForContentRect_styleMask(content, style, main);
    whole.size.height - content.size.height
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
