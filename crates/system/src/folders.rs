//! Where my-mail keeps what is the user's: each a folder of its own, `None` where the system names no place.
//!
//! | | Linux | Windows | macOS |
//! | --- | --- | --- | --- |
//! | [`data`] | `$XDG_DATA_HOME/my-mail` | `%LOCALAPPDATA%\my-mail` | `~/Library/Application Support/my-mail` |
//! | [`settings`] | `$XDG_CONFIG_HOME/my-mail` | the same | the same |
//! | [`state`] | `$XDG_STATE_HOME/my-mail` | the same | the same |
//! | [`cache`] | `$XDG_CACHE_HOME/my-mail` | `%LOCALAPPDATA%\my-mail\cache` | `~/Library/Caches/my-mail` |
//!
//! Linux follows the XDG Base Directory specification; Flatpak sets the variables to the sandbox's folders. On Windows
//! nothing is in the part of the profile that follows the user to other computers: a database must not.

use std::path::{Path, PathBuf};

use crate::ours::{Kind, Ours};

// Each is compiled for the tests everywhere: they only put names together.
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos;
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod windows;
#[cfg(any(not(any(windows, target_os = "macos")), test))]
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
mod xdg;

#[cfg(target_os = "macos")]
use macos as here;
#[cfg(windows)]
use windows as here;
#[cfg(not(any(windows, target_os = "macos")))]
use xdg as here;

/// The name of my-mail's folder in the system's.
const NAME: &str = "my-mail";

crate::ours! {
    /// What is a folder of its own on the other systems.
    enum InData {
        Cache = "cache", Kind::Everything;
    }
}

/// What of the other folders is in the one for data, where the system has them together: on Windows.
pub const IN_DATA: &[Ours] = InData::ALL;

/// What a folder is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Data,
    Settings,
    State,
    Cache,
}

/// The folder an environment variable names.
fn absolute(variable: &str) -> Option<PathBuf> {
    usable(PathBuf::from(std::env::var_os(variable)?))
}

/// A folder named by a relative path, or by nothing, does not count.
fn usable(folder: PathBuf) -> Option<PathBuf> {
    folder.is_absolute().then_some(folder)
}

/// The database and the files that belong to it.
#[must_use]
pub fn data() -> Option<PathBuf> {
    here::folder(Purpose::Data, absolute)
}

/// The settings file.
#[must_use]
pub fn settings() -> Option<PathBuf> {
    here::folder(Purpose::Settings, absolute)
}

/// What my-mail remembers of its own runs.
#[must_use]
pub fn state() -> Option<PathBuf> {
    here::folder(Purpose::State, absolute)
}

/// Where the user keeps documents, for a first proposal of where to save something. Nothing of my-mail's own is kept there, and it need not be
/// there: a sandbox does not see it.
#[must_use]
pub fn documents() -> Option<PathBuf> {
    here::documents(absolute)
}

/// `path` as it is shown to people: "Documents / Mail 2026" for what is below their home folder, else the whole path.
#[must_use]
pub fn spoken(path: &Path) -> String {
    spoken_from(path, here::home(absolute).as_deref())
}

fn spoken_from(path: &Path, home: Option<&Path>) -> String {
    let below = home.and_then(|home| path.strip_prefix(home).ok());
    let Some(below) = below
        .or_else(|| here::outside(path))
        .filter(|below| *below != Path::new(""))
    else {
        return path.to_string_lossy().into_owned();
    };
    let names: Vec<_> = below.iter().map(|name| name.to_string_lossy()).collect();
    names.join(" / ")
}

/// What can go at any time.
#[must_use]
pub fn cache() -> Option<PathBuf> {
    here::folder(Purpose::Cache, absolute)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    type Folder = fn(Purpose, fn(&str) -> Option<PathBuf>) -> Option<PathBuf>;

    const ALL: [Purpose; 4] = [
        Purpose::Data,
        Purpose::Settings,
        Purpose::State,
        Purpose::Cache,
    ];

    fn found(folder: Folder, variables: fn(&str) -> Option<PathBuf>) -> [Option<PathBuf>; 4] {
        ALL.map(|purpose| folder(purpose, variables))
    }

    /// `parts` below each other, with this system's separator.
    #[allow(clippy::unnecessary_wraps)] // As the functions it is compared with.
    fn path(parts: &[&str]) -> Option<PathBuf> {
        Some(parts.iter().collect())
    }

    #[test]
    fn xdg_has_a_variable_for_each_and_a_default_below_home() {
        let all = found(xdg::folder, |name| Some(PathBuf::from(name)));
        assert_eq!(
            all,
            [
                path(&["XDG_DATA_HOME", "my-mail"]),
                path(&["XDG_CONFIG_HOME", "my-mail"]),
                path(&["XDG_STATE_HOME", "my-mail"]),
                path(&["XDG_CACHE_HOME", "my-mail"]),
            ]
        );
        let home = found(xdg::folder, |name| {
            (name == "HOME").then(|| PathBuf::from("me"))
        });
        assert_eq!(
            home,
            [
                path(&["me", ".local", "share", "my-mail"]),
                path(&["me", ".config", "my-mail"]),
                path(&["me", ".local", "state", "my-mail"]),
                path(&["me", ".cache", "my-mail"]),
            ]
        );
    }

    #[test]
    fn windows_has_one_place_that_stays_on_this_computer() {
        let all = found(windows::folder, |name| {
            (name == "LOCALAPPDATA").then(|| PathBuf::from("local"))
        });
        let one = path(&["local", "my-mail"]);
        assert_eq!(all[..3], [one.clone(), one.clone(), one]);
        assert_eq!(all[3], path(&["local", "my-mail", "cache"]));
        // A program started without its variables.
        let profile = windows::folder(Purpose::Data, |name| {
            (name == "USERPROFILE").then(|| PathBuf::from("me"))
        });
        assert_eq!(profile, path(&["me", "AppData", "Local", "my-mail"]));
    }

    #[test]
    fn macos_has_the_library() {
        let all = found(macos::folder, |name| {
            (name == "HOME").then(|| PathBuf::from("me"))
        });
        let support = path(&["me", "Library", "Application Support", "my-mail"]);
        assert_eq!(all[..3], [support.clone(), support.clone(), support]);
        assert_eq!(all[3], path(&["me", "Library", "Caches", "my-mail"]));
    }

    #[test]
    fn only_a_whole_path_counts() {
        for folder in ["", "relative/data", "./data", "~/data"] {
            assert_eq!(usable(folder.into()), None, "{folder}");
        }
        let whole = std::env::temp_dir();
        assert_eq!(usable(whole.clone()), Some(whole));
    }

    /// A name that is no Unicode: a byte or a half character that stands for nothing.
    #[cfg(unix)]
    fn odd_name() -> OsString {
        std::os::unix::ffi::OsStringExt::from_vec(b"/data/\xff\xfe".to_vec())
    }

    #[cfg(windows)]
    fn odd_name() -> OsString {
        let wide: Vec<_> = "C:\\data\\".encode_utf16().chain([0xdcff]).collect();
        std::os::windows::ffi::OsStringExt::from_wide(&wide)
    }

    #[test]
    fn a_name_that_is_no_unicode_stays_as_it_is() {
        assert_eq!(odd_name().to_str(), None);
        for (folder, below) in [
            (xdg::folder as Folder, None),
            (windows::folder, None),
            (macos::folder, Some("Library/Application Support")),
        ] {
            let mut expected = PathBuf::from(odd_name());
            expected.extend(below);
            let found = folder(Purpose::Data, |_| usable(odd_name().into()));
            assert_eq!(found, Some(expected.join(NAME)));
        }
    }

    #[test]
    fn without_a_home_there_is_no_folder() {
        for folder in [xdg::folder as Folder, windows::folder, macos::folder] {
            assert_eq!(found(folder, |_| None), [None, None, None, None]);
        }
    }

    #[test]
    fn this_process_gets_absolute_folders_of_its_own_name() {
        for folder in [data(), settings(), state(), cache()].into_iter().flatten() {
            assert!(folder.is_absolute());
            assert!(folder.components().any(|part| part.as_os_str() == NAME));
        }
    }

    #[test]
    fn documents_are_where_the_user_has_them() {
        assert_eq!(
            macos::documents(|name| (name == "HOME").then(|| "me".into())),
            path(&["me", "Documents"])
        );
        assert_eq!(
            windows::documents(|name| (name == "USERPROFILE").then(|| "me".into())),
            path(&["me", "Documents"])
        );
        for documents in [macos::documents, windows::documents, xdg::documents] {
            assert_eq!(documents(|_| None), None);
        }
    }

    // Its paths are absolute on no other system.
    #[cfg(unix)]
    #[test]
    fn a_linux_desktop_writes_down_where_they_are() {
        let home = std::path::Path::new("/home/me");
        let found = |text| xdg::documents_in(text, home);
        let is = |folder: &str| Some(PathBuf::from(folder));
        assert_eq!(
            found(
                "# comment\nXDG_MUSIC_DIR=\"$HOME/Musik\"\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\n"
            ),
            is("/home/me/Dokumente")
        );
        assert_eq!(
            found("  XDG_DOCUMENTS_DIR = \"/data/a \\\"b\\\"\"  "),
            is("/data/a \"b\"")
        );
        // The home folder itself stands for "none".
        assert_eq!(found("XDG_DOCUMENTS_DIR=\"$HOME/\""), None);
        assert_eq!(found("XDG_DOCUMENTS_DIR=\"Documents\""), None);
        assert_eq!(found("XDG_DOCUMENTS_DIR=$HOME/Documents"), None);
        assert_eq!(found(""), None);
    }

    #[test]
    fn a_place_is_told_from_the_home_folder() {
        let home = std::path::absolute("me").unwrap();
        let spoken = |path: &Path| spoken_from(path, Some(&home));
        assert_eq!(
            spoken(&home.join("Documents").join("Mail 2026")),
            "Documents / Mail 2026"
        );
        // The home folder itself, and what is elsewhere.
        assert_eq!(spoken(&home), home.to_string_lossy());
        let other = std::path::absolute("other").unwrap();
        assert_eq!(spoken(&other), other.to_string_lossy());
        assert_eq!(spoken_from(&other, None), other.to_string_lossy());
    }

    #[test]
    fn a_place_the_sandbox_lets_in_has_the_name_it_has_outside() {
        let outside = |path: &'static str| xdg::outside(Path::new(path));
        assert_eq!(
            outside("/run/user/1000/doc/a1b2c3/Documents/Mail"),
            Some(Path::new("Documents/Mail"))
        );
        for other in ["/run/user/1000/doc", "/run/media/me/stick", "/home/me/doc"] {
            assert_eq!(outside(other), None, "{other}");
        }
    }
}
