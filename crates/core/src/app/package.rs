//! How this copy of my-mail came to the computer.

use std::path::Path;

/// The package my-mail was installed from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Package {
    /// The Flatpak.
    Flatpak,
    /// The `.deb`.
    Deb,
    /// The `.rpm`.
    Rpm,
    /// The `AppImage`.
    AppImage,
    /// Windows' `.exe`.
    Windows,
    /// The Mac's `.dmg`.
    MacOs,
}

/// In the Flatpak's sandbox, and only there.
const FLATPAK: &str = "/.flatpak-info";
/// Seen from the folder of the program: one word that says which package it came with (`docs/DEVELOPMENT.md`, "Packages").
const WORD: &str = "../share/my-mail/package";
/// Beside the program on Windows: what the installer put there (`packaging/windows/my-mail.iss`).
const INSTALLED: &str = "my-mail.files";

impl Package {
    /// This copy's; `None` for one that was built from the source code.
    #[must_use]
    pub fn of_this_copy() -> Option<Self> {
        if cfg!(target_os = "linux") && Path::new(FLATPAK).exists() {
            return Some(Self::Flatpak);
        }
        let program = std::env::current_exe().ok()?;
        Self::around(program.parent()?)
    }

    /// The package of the program in this folder.
    fn around(folder: &Path) -> Option<Self> {
        if cfg!(windows) {
            return folder.join(INSTALLED).is_file().then_some(Self::Windows);
        }
        if cfg!(target_os = "macos") {
            return folder.ends_with("Contents/MacOS").then_some(Self::MacOs);
        }
        let word = std::fs::read_to_string(folder.join(WORD)).ok()?;
        match word.trim() {
            "deb" => Some(Self::Deb),
            "rpm" => Some(Self::Rpm),
            "AppImage" => Some(Self::AppImage),
            _ => None,
        }
    }

    /// Its name, as it stands behind the version.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Flatpak => "Flatpak",
            Self::Deb => ".deb",
            Self::Rpm => ".rpm",
            Self::AppImage => "AppImage",
            Self::Windows => "Windows, installed",
            Self::MacOs => "macOS",
        }
    }

    /// The ending of the file it is downloaded as.
    #[must_use]
    pub const fn file(self) -> &'static str {
        match self {
            Self::Flatpak => ".flatpak",
            Self::Deb => ".deb",
            Self::Rpm => ".rpm",
            Self::AppImage => ".AppImage",
            Self::Windows => ".exe",
            Self::MacOs => ".dmg",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_from_source_has_no_package() {
        assert_eq!(Package::of_this_copy(), None);
    }

    #[test]
    #[cfg(not(any(windows, target_os = "macos")))]
    fn the_word_beside_the_program_says_which_it_is() {
        let top = tempfile::tempdir().unwrap();
        let (programs, shared) = (top.path().join("bin"), top.path().join("share/my-mail"));
        std::fs::create_dir_all(&programs).unwrap();
        std::fs::create_dir_all(&shared).unwrap();
        assert_eq!(Package::around(&programs), None);
        for (word, package) in [
            ("deb\n", Some(Package::Deb)),
            ("rpm\n", Some(Package::Rpm)),
            ("AppImage\n", Some(Package::AppImage)),
            ("snap\n", None),
            ("", None),
        ] {
            std::fs::write(shared.join("package"), word).unwrap();
            assert_eq!(Package::around(&programs), package, "{word}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn the_installer_s_list_says_that_it_was_installed() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(Package::around(folder.path()), None);
        std::fs::write(folder.path().join(INSTALLED), "").unwrap();
        assert_eq!(Package::around(folder.path()), Some(Package::Windows));
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_bundle_is_the_package() {
        let program = Path::new("/Applications/my-mail.app/Contents/MacOS");
        assert_eq!(Package::around(program), Some(Package::MacOs));
        assert_eq!(Package::around(Path::new("/opt/bin")), None);
    }
}
