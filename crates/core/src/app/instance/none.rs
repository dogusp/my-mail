//! macOS starts a program in a bundle once, brings it to the front when it is opened again, and hands it links as events.
//! There is nothing to claim. Two started from a terminal are two; the second remembers nothing of its run
//! (`note.rs`).

use tokio::sync::mpsc;

use super::super::Input;
use super::{Arrived, Claimed};
use crate::accounts::Bus;

/// There is none to hold.
pub(crate) enum Instance {}

impl Instance {
    #[allow(clippy::unused_async)] // The same on every system.
    pub(in crate::app) async fn release(self) {
        match self {}
    }
}

/// Every start is its own.
#[allow(clippy::unused_async)] // The same on every system.
pub(crate) async fn claim(
    _bus: &Bus,
    _inputs: &mpsc::UnboundedSender<Input>,
    _started_with: &Arrived,
) -> Claimed {
    Claimed::NoBus
}
