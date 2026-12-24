//! Whether the computer is online, and whether its connection costs money by its use.
//!
//! The application says so where it can ([`SystemFacts`]: on Windows and macOS, from Qt). Otherwise the freedesktop
//! portal does ([`monitor`]); where there is none it is [`Connectivity::Unknown`]: a sign-in is not tried again by
//! itself, and the engines find out by trying.

#[cfg(not(any(windows, target_os = "macos")))]
mod monitor;
#[cfg(any(windows, target_os = "macos"))]
#[path = "network/no_monitor.rs"]
mod monitor;

use my_mail_sync::Connectivity;
use tokio::sync::watch;

use super::Bus;
use crate::facts::SystemFacts;

#[cfg(all(test, not(any(windows, target_os = "macos"))))]
pub(crate) use monitor::tests;

/// Follows the network and publishes it on `state` and `metered`, until nobody listens or nobody tells any more.
pub(crate) async fn follow(
    facts: Option<SystemFacts>,
    bus: Bus,
    state: watch::Sender<Connectivity>,
    metered: watch::Sender<bool>,
) {
    match facts {
        Some(facts) => facts.follow_network(&state, &metered).await,
        None => monitor::follow(bus, state, metered).await,
    }
}
