//! Windows and macOS: the system's own shell opens what the portal opens on Linux.

use std::fs::File;
use std::path::Path;

use my_mail_system::opener::{self, OpenError};

use super::super::{Bus, ParentWindow};
use super::BrowserError;

impl From<OpenError> for BrowserError {
    fn from(error: OpenError) -> Self {
        Self::Refused(match error {
            OpenError::Dismissed => 1,
            OpenError::NoApplication | OpenError::Refused => 2,
        })
    }
}

/// Opens `url` in the user's browser. There is no bus here, and the browser is a window of its own.
pub(crate) async fn open_uri(
    _bus: &Bus,
    url: &str,
    _window: &ParentWindow,
) -> Result<(), BrowserError> {
    let url = url.to_owned();
    ask(move || opener::open_link(&url)).await
}

/// Opens the file at `path` with the user's application for it. `file` is the same one, held open, so that it is not
/// taken away meanwhile.
pub(crate) async fn open_file(
    _bus: &Bus,
    path: &Path,
    _file: &File,
    _window: &ParentWindow,
) -> Result<(), BrowserError> {
    let path = path.to_owned();
    ask(move || opener::open_file(&path)).await
}

async fn ask(
    open: impl FnOnce() -> Result<(), OpenError> + Send + 'static,
) -> Result<(), BrowserError> {
    let asked = tokio::task::spawn_blocking(open).await;
    // The thread is gone only when the core is.
    Ok(asked.map_err(|_| BrowserError::NoAnswer)??)
}
