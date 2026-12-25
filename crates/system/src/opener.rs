//! Opens links in the user's browser and files in the user's application for them.
//!
//! Both wait for the system and are to be called where that is allowed.

#[cfg(target_os = "macos")]
#[path = "opener/macos.rs"]
mod here;
#[cfg(windows)]
#[path = "opener/windows.rs"]
mod here;

use std::path::Path;

use url::Url;

/// Why something was not opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    /// The user was asked, and thought better of it.
    #[error("the user decided against it")]
    Dismissed,
    /// There is no application for it.
    #[error("there is no application for it")]
    NoApplication,
    /// The system did not do it, for a reason of its own.
    #[error("the system did not open it")]
    Refused,
}

/// The kinds of link that are opened. Any other could start a program or name a file.
const KINDS: [&str; 3] = ["https", "http", "mailto"];

/// Opens a web page or a mail address.
///
/// # Errors
///
/// When it is neither, or the system does not open it.
pub fn open_link(link: &str) -> Result<(), OpenError> {
    here::open_link(&usual(link)?)
}

/// `link` as it is safe to hand over.
fn usual(link: &str) -> Result<Url, OpenError> {
    Url::parse(link)
        .ok()
        .filter(|link| KINDS.contains(&link.scheme()))
        .ok_or(OpenError::Refused)
}

/// Opens the file at `path`, which must be absolute. Whether it is a program is for the caller to find out before.
///
/// # Errors
///
/// When the system does not open it.
pub fn open_file(path: &Path) -> Result<(), OpenError> {
    if !path.is_absolute() {
        return Err(OpenError::Refused);
    }
    here::open_file(path)
}

/// Shows the folder that `path`, which must be absolute, is in.
///
/// # Errors
///
/// When the system does not show it.
pub fn open_folder_of(path: &Path) -> Result<(), OpenError> {
    open_file(path.parent().ok_or(OpenError::Refused)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pages_and_mail_addresses_are_links() {
        for link in [
            "https://example.com/a?b=c",
            "HTTP://127.0.0.1:8080/",
            "mailto:ann@example.com?subject=Hello%20there",
        ] {
            assert!(usual(link).is_ok(), "{link}");
        }
        for link in [
            "",
            "calc.exe",
            "example.com",
            "C:\\Windows\\System32\\calc.exe",
            "\\\\server\\share\\a.exe",
            "file:///C:/Windows/System32/calc.exe",
            "ms-settings:privacy",
            "javascript:alert(1)",
        ] {
            assert_eq!(open_link(link), Err(OpenError::Refused), "{link}");
        }
    }

    #[test]
    fn a_file_has_its_whole_path() {
        assert_eq!(open_file(Path::new("a.txt")), Err(OpenError::Refused));
        for path in ["", "a.txt", "folder/a.txt"] {
            assert_eq!(
                open_folder_of(Path::new(path)),
                Err(OpenError::Refused),
                "{path}"
            );
        }
    }
}
