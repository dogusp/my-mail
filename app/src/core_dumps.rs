//! No core dumps: one holds the messages that were open and the tokens in use, and stays on the disk
//! where the crash was, or with the system's crash reporter.

use std::io;

#[cfg(unix)]
#[path = "core_dumps/unix.rs"]
mod here;
#[cfg(windows)]
#[path = "core_dumps/windows.rs"]
mod here;

/// Turns them off for this process and all it starts, the message view's engine among them, whose
/// processes hold the messages too.
pub(crate) fn turn_off() -> io::Result<()> {
    here::turn_off()
}
