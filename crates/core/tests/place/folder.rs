//! Windows and macOS: a name of its own. On macOS it is that of a folder; Windows makes it a part of its pipe's name.

use my_mail_core::Bus;

/// Gone when dropped.
pub(crate) struct Place(tempfile::TempDir);

impl Place {
    /// Whether the running one hears of an activation token: only Linux has them.
    pub(crate) const HEARS_ACTIVATION: bool = false;

    pub(crate) fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    pub(crate) fn bus(&self) -> Bus {
        // Nothing that parts folders is in the name of a pipe.
        let folder = self.0.path().to_str().unwrap();
        Bus::Address(if cfg!(windows) {
            folder.replace(['\\', '/', ':'], "-")
        } else {
            folder.to_owned()
        })
    }

    /// Where no my-mail can be found.
    pub(crate) fn nowhere() -> Bus {
        // No folder can be made in a device, and no pipe has so long a name.
        Bus::Address(format!("/dev/null/{}", "a".repeat(300)))
    }
}
