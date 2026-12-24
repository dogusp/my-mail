//! Windows and macOS have no portals.

use tokio::sync::mpsc;

use super::{AppearanceSource, SystemAppearance};

/// The defaults.
#[allow(clippy::unused_async)] // The same on every system.
pub(super) async fn read(
    _source: AppearanceSource,
    told: &mpsc::UnboundedSender<SystemAppearance>,
) {
    // The receiver is gone only when the core stops.
    let _ = told.send(SystemAppearance::default());
}
