//! Windows. Its certificate stores are not read yet: that comes with the port, which has to see it work. Until then
//! only Mozilla's list and the person's own certificates count, which trusts nobody too many.

use super::Found;

pub(crate) fn read() -> Found {
    tracing::info!("the system's own certificates are not read on Windows yet");
    Found::default()
}
