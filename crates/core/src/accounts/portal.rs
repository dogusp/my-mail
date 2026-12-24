//! Opening the sign-in page and links in the user's browser, and attachments in the user's applications.
//!
//! - On Linux ([`openuri`]) the freedesktop portal does it, inside Flatpak and outside.
//! - On Windows and macOS (`shell`) the system's own shell.

#[cfg(not(any(windows, target_os = "macos")))]
mod openuri;
#[cfg(any(windows, target_os = "macos"))]
mod shell;

use std::fmt;

#[cfg(all(test, not(any(windows, target_os = "macos"))))]
pub(crate) use openuri::request_path;
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) use openuri::{Asking, open_file, open_uri};
#[cfg(any(windows, target_os = "macos"))]
pub(crate) use shell::{open_file, open_uri};

/// Why the browser could not be opened. Every one leads to state 2 ("Couldn't open your
/// browser"), where the user copies the link instead.
#[derive(Debug)]
pub(crate) enum BrowserError {
    /// No session bus, or no portal on it, or the bus failed. The D-Bus error itself is not
    /// kept: nothing shows it, and its text can name the bus's address.
    #[cfg_attr(
        any(windows, target_os = "macos"),
        expect(dead_code, reason = "there is no bus to reach")
    )]
    Unreachable,
    /// The portal answered that it did not open the page: 1 when the user dismissed the desktop's
    /// question, 2 for any other reason.
    Refused(u32),
    /// The portal went away before it answered.
    NoAnswer,
}

impl BrowserError {
    /// The variant's name, for the log: never the D-Bus error's text, which can name the bus's
    /// address.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::Refused(1) => "dismissed",
            Self::Refused(_) => "refused",
            Self::NoAnswer => "no answer",
        }
    }
}

impl fmt::Display for BrowserError {
    /// One sentence without the D-Bus error's text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable => f.write_str("the OpenURI portal cannot be reached"),
            Self::Refused(1) => f.write_str("the question which application to use was dismissed"),
            Self::Refused(code) => write!(f, "the OpenURI portal did not open the page ({code})"),
            Self::NoAnswer => f.write_str("the OpenURI portal went away without an answer"),
        }
    }
}
