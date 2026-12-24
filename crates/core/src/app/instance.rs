//! One my-mail at a time: another start hands over what it was started with to the running one, and ends.
//!
//! - On Linux ([`dbus`]) the running one owns a name on the session bus.
//! - On Windows (`pipe`) it has a named pipe that this user alone can open.
//! - On macOS (`socket`) it has a lock and a socket in the user's own folder.

#[cfg(not(any(windows, target_os = "macos")))]
mod dbus;
#[cfg(windows)]
mod pipe;
/// Tested on every system that has such sockets.
#[cfg(any(target_os = "macos", all(unix, test)))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod socket;
/// What is said through the pipe and the socket, tested everywhere.
#[cfg(any(windows, target_os = "macos", test))]
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
mod words;

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) use dbus::{Instance, claim};
#[cfg(windows)]
pub(crate) use pipe::{Instance, claim};
#[cfg(target_os = "macos")]
pub(crate) use socket::{Instance, claim};

/// Whether another one runs, and the link of this start comes later than the start.
#[cfg(target_os = "macos")]
pub(crate) use socket::another_runs as awaits_link;

/// Never: here a link comes with the start.
#[cfg(not(target_os = "macos"))]
pub(crate) fn awaits_link(_bus: &crate::accounts::Bus) -> bool {
    false
}

/// The longest activation token passed on.
const LONGEST_TOKEN: usize = 1024;

/// What another start asked for.
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct Arrived {
    /// A link to write from.
    pub(super) link: Option<String>,
    /// The XDG activation token.
    pub(super) activation: Option<String>,
}

/// What became of the claim.
pub(crate) enum Claimed<Held = Instance> {
    /// This is the one.
    Ours(Held),
    /// Another one runs and took over what this one was started with.
    HandedOver,
    /// Another one runs and does not answer.
    NotAnswering,
    /// There is no bus, or no place for it: every start is its own.
    NoBus,
}

/// `token`, if it can be one.
pub(super) fn usable_token(token: &str) -> Option<String> {
    let usable = !token.is_empty()
        && token.len() <= LONGEST_TOKEN
        && token.chars().all(|c| c.is_ascii_graphic() || c == ' ');
    usable.then(|| token.to_owned())
}
