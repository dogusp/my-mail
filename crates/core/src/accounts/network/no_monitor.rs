//! Windows and macOS have no portal that watches the network.

use my_mail_sync::Connectivity;
use tokio::sync::watch;

use super::super::Bus;

/// Leaves both as they began.
#[allow(clippy::unused_async)] // The same on every system.
pub(super) async fn follow(
    _bus: Bus,
    _state: watch::Sender<Connectivity>,
    _metered: watch::Sender<bool>,
) {
}
