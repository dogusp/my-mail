//! Windows and macOS: no timer that follows the wall clock is used, and the clock is looked at now and then.

use std::io;

use my_mail_model::Timestamp;

/// There is none.
#[derive(Debug)]
pub(super) enum Alarm {}

impl Alarm {
    pub(super) fn new() -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[allow(clippy::unused_async)] // The same on every system.
    pub(super) async fn until(&self, _time: Timestamp) -> io::Result<()> {
        match *self {}
    }
}
