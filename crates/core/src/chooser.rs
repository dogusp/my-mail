//! The system's file chooser: where an attachment is saved, and which files are attached. On Linux the freedesktop portal
//! shows it (`chooser/portal.rs`), on Windows and macOS the system itself (`chooser/dialog.rs`).

#[cfg(any(windows, target_os = "macos"))]
mod dialog;
#[cfg(not(any(windows, target_os = "macos")))]
mod portal;

use std::fmt;
use std::path::PathBuf;

use my_mail_model::SafeFileName;

#[cfg(any(windows, target_os = "macos"))]
pub(crate) use dialog::choose;
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) use portal::choose;

/// What the user is to choose.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileChoice {
    /// Where to save one file, first proposed under this name.
    SaveAs(SafeFileName),
    /// A folder to save several files in.
    SaveIn,
    /// Files to attach, any number of them.
    Open {
        /// Only pictures, for the text.
        pictures: bool,
    },
    /// One file with a key or certificate.
    Key {
        /// Our own, with its private half; otherwise somebody else's.
        own: bool,
    },
    /// The one file Google gives for the user's own client.
    GoogleClient,
    /// Files with old mail, any number of them.
    OldMail,
    /// A folder with old mail in it. No system lets files and folders be chosen in one window.
    OldMailFolder,
    /// A folder mail is saved in as files.
    MailFolder,
}

impl fmt::Debug for FileChoice {
    /// Without the name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SaveAs(_) => "SaveAs",
            Self::SaveIn => "SaveIn",
            Self::Open { .. } => "Open",
            Self::Key { .. } => "Key",
            Self::GoogleClient => "GoogleClient",
            Self::OldMail => "OldMail",
            Self::OldMailFolder => "OldMailFolder",
            Self::MailFolder => "MailFolder",
        })
    }
}

/// What came of it.
#[derive(Clone, PartialEq, Eq)]
pub enum Chosen {
    /// The user chose this.
    Path(PathBuf),
    /// The user chose these; at least one.
    Files(Vec<PathBuf>),
    /// The user chose nothing.
    Cancelled,
    /// There is no file chooser, or it failed.
    Failed,
}

impl fmt::Debug for Chosen {
    /// Without the path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Path(_) => "Path",
            Self::Files(_) => "Files",
            Self::Cancelled => "Cancelled",
            Self::Failed => "Failed",
        })
    }
}

/// The endings files with old mail have. Those of Thunderbird have none, so the others can be chosen too.
const OLD_MAIL: [&str; 3] = ["pst", "mbox", "eml"];

/// What stands over the chooser.
fn title(choice: &FileChoice) -> &'static str {
    match choice {
        FileChoice::SaveAs(_) => "Save file",
        FileChoice::SaveIn => "Save all files in",
        FileChoice::Open { pictures: true } => "Insert pictures",
        FileChoice::Open { pictures: false } => "Attach files",
        FileChoice::Key { own: true } => "Bring in a key",
        FileChoice::Key { own: false } => "Add from a file",
        FileChoice::GoogleClient => "Choose the file from Google",
        FileChoice::OldMail | FileChoice::OldMailFolder => "Bring in mail",
        FileChoice::MailFolder => "Save as files",
    }
}

/// The endings of files with keys (DESIGN §3.40, §3.41).
const fn endings(own: bool) -> [&'static str; 4] {
    if own {
        ["asc", "gpg", "p12", "pfx"]
    } else {
        ["asc", "gpg", "cer", "pem"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_names_no_file() {
        assert_eq!(
            format!("{:?}", FileChoice::SaveAs(SafeFileName::new("plan 1.pdf"))),
            "SaveAs"
        );
        assert_eq!(format!("{:?}", FileChoice::SaveIn), "SaveIn");
        assert_eq!(format!("{:?}", FileChoice::MailFolder), "MailFolder");
        assert_eq!(format!("{:?}", FileChoice::Open { pictures: true }), "Open");
        assert_eq!(format!("{:?}", FileChoice::Key { own: true }), "Key");
        assert_eq!(format!("{:?}", Chosen::Path("/secret".into())), "Path");
        assert_eq!(
            format!("{:?}", Chosen::Files(vec!["/secret".into()])),
            "Files"
        );
    }
}
