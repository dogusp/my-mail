//! macOS's quarantine: an attribute of the file, which Gatekeeper reads before anything in it runs.

use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use rustix::fs::{XattrFlags, setxattr};

pub(super) fn set(path: &Path) -> io::Result<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let seconds = now.map_or(0, |since| since.as_secs());
    // Flags (0081: downloaded, and the user has not agreed to it yet), the time, the program, and no event's id.
    let value = format!("0081;{seconds:08x};my-mail;");
    setxattr(
        path,
        "com.apple.quarantine",
        value.as_bytes(),
        XattrFlags::empty(),
    )?;
    Ok(())
}
