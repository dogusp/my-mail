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

/// Opens `url` in the user's browser. The browser is a window of its own.
pub(crate) async fn open_uri(
    bus: &Bus,
    url: &str,
    _window: &ParentWindow,
) -> Result<(), BrowserError> {
    let url = url.to_owned();
    ask(bus, move || opener::open_link(&url)).await
}

/// Opens the file at `path` with the user's application for it. `file` is the same one, held open, so that it is not
/// taken away meanwhile.
pub(crate) async fn open_file(
    bus: &Bus,
    path: &Path,
    _file: &File,
    _window: &ParentWindow,
) -> Result<(), BrowserError> {
    let path = path.to_owned();
    ask(bus, move || opener::open_file(&path)).await
}

/// Shows the folder the file at `path` is in.
pub(crate) async fn open_folder_of(
    bus: &Bus,
    path: &Path,
    _file: &File,
    _window: &ParentWindow,
) -> Result<(), BrowserError> {
    let path = path.to_owned();
    ask(bus, move || opener::open_folder_of(&path)).await
}

/// Shows the folder at `path` in the user's file manager. Nothing else is opened: what is there may have been exchanged for a program.
pub(crate) async fn open_folder(
    bus: &Bus,
    path: &Path,
    _window: &ParentWindow,
) -> Result<(), BrowserError> {
    let path = path.to_owned();
    ask(bus, move || {
        if !path.is_dir() {
            return Err(OpenError::Refused);
        }
        opener::open_file(&path)
    })
    .await
}

/// A bus of another address is a test's, which has no shell: nothing may open on the screen of whoever runs it.
async fn ask(
    bus: &Bus,
    open: impl FnOnce() -> Result<(), OpenError> + Send + 'static,
) -> Result<(), BrowserError> {
    if matches!(bus, Bus::Address(_)) {
        return Err(BrowserError::Unreachable);
    }
    let asked = tokio::task::spawn_blocking(open).await;
    // The thread is gone only when the core is.
    Ok(asked.map_err(|_| BrowserError::NoAnswer)??)
}
