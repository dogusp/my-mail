//! The limit of a core dump's size.

use std::io;

use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

/// The limit is one byte and not none: no file can be that small, and it is the one value at which
/// Linux also leaves a crash reporter alone that the system pipes dumps to, which it runs for a limit
/// of 0. `PR_SET_DUMPABLE` would keep a debugger of the same user away as well, but then `/proc` of the
/// process belongs to root: desktop portals could not see who calls them, and Chromium could not
/// set up its sandbox.
pub(super) fn turn_off() -> io::Result<()> {
    let Rlimit { maximum, .. } = getrlimit(Resource::Core);
    let limit = Rlimit {
        current: Some(maximum.map_or(1, |maximum| maximum.min(1))),
        maximum,
    };
    Ok(setrlimit(Resource::Core, limit)?)
}
