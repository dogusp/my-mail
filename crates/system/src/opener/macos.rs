//! macOS's workspace. **Not tried yet**: it compiles, and never ran.

use std::path::Path;

use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};
use url::Url;

use super::OpenError;

pub(super) fn open_link(link: &Url) -> Result<(), OpenError> {
    let link = NSURL::URLWithString(&NSString::from_str(link.as_str()));
    let link = link.ok_or(OpenError::Refused)?;
    open(&link)
}

pub(super) fn open_file(path: &Path) -> Result<(), OpenError> {
    let path = path.to_str().ok_or(OpenError::Refused)?;
    open(&NSURL::fileURLWithPath(&NSString::from_str(path)))
}

fn open(what: &NSURL) -> Result<(), OpenError> {
    // It says only whether an application was found.
    if NSWorkspace::sharedWorkspace().openURL(what) {
        Ok(())
    } else {
        Err(OpenError::NoApplication)
    }
}
