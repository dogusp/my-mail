//! No core dumps: one holds the messages that were open and the tokens in use, and stays on the disk
//! where the crash was, or with the system's crash reporter.

use rustix::io::Errno;
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

/// Turns them off for this process and all it starts, the message view's engine among them, whose
/// processes hold the messages too.
///
/// The limit is one byte and not none: no file can be that small, and it is the one value at which
/// Linux also leaves a crash reporter alone that the system pipes dumps to, which it runs for a limit
/// of 0. `PR_SET_DUMPABLE` would keep a debugger of the same user away as well, but then `/proc` of the
/// process belongs to root: desktop portals could not see who calls them, and Chromium could not
/// set up its sandbox.
pub(crate) fn turn_off() -> Result<(), Errno> {
    let Rlimit { maximum, .. } = getrlimit(Resource::Core);
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(maximum.map_or(1, |maximum| maximum.min(1))),
            maximum,
        },
    )
}
