//! macOS's answer. **Not tried yet**: it compiles, and never ran.
#![allow(unsafe_code)] // What the block is given is a pointer of Apple's.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSBundle, NSString, NSURL};
use objc2_user_notifications::{
    UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter,
};

/// The page of all programs' notifications.
const PAGE: &str = "x-apple.systempreferences:com.apple.Notifications-Settings.extension";

fn identifier() -> Option<String> {
    let identifier = NSBundle::mainBundle().bundleIdentifier()?;
    Some(identifier.to_string())
}

pub(super) fn ask(answer: impl Fn(bool) + Send + 'static) {
    if identifier().is_none() {
        // Outside a bundle the first call would end the process.
        return;
    }
    let told = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: the centre gives settings that live until the block ends.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        answer(status == UNAuthorizationStatus::Denied);
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getNotificationSettingsWithCompletionHandler(&told);
}

pub(super) fn open_settings() {
    let own = identifier().map(|own| format!("{PAGE}?id={own}"));
    let page = own.unwrap_or_else(|| PAGE.to_owned());
    let opened = NSURL::URLWithString(&NSString::from_str(&page))
        .is_some_and(|page| NSWorkspace::sharedWorkspace().openURL(&page));
    if !opened {
        tracing::warn!("the system's settings could not be opened");
    }
}
