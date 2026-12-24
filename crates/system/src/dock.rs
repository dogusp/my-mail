//! my-mail's icon in the Mac's Dock (`docs/DESIGN.md` §3.46). **Not tried yet**: it compiles, and never ran.

use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_foundation::NSString;

/// Writes `words` on the icon; nothing for none.
pub fn set_number(words: &str) {
    // Everything of Qt's is on the main thread, and so is whoever knows the number.
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let words = (!words.is_empty()).then(|| NSString::from_str(words));
    NSApplication::sharedApplication(main)
        .dockTile()
        .setBadgeLabel(words.as_deref());
}
