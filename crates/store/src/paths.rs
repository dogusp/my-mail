//! Where the database lives: `$XDG_DATA_HOME/my-mail/mail.db`, by the XDG Base Directory
//! specification.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::StoreError;

/// The name of my-mail's directory inside the user's data directory.
pub const DATA_DIRECTORY_NAME: &str = "my-mail";

/// The name of the database file inside my-mail's data directory.
pub const DATABASE_FILE_NAME: &str = "mail.db";

/// my-mail's data directory, `$XDG_DATA_HOME/my-mail`, from this process's environment.
///
/// Inside Flatpak the sandbox sets `XDG_DATA_HOME` to the app's own folder, so the same rule finds
/// it there.
///
/// # Errors
///
/// [`StoreError::NoDataDirectory`] when neither variable gives an absolute path (see
/// [`data_directory_from`]).
pub fn default_data_directory() -> Result<PathBuf, StoreError> {
    data_directory_from(
        env::var_os("XDG_DATA_HOME").as_deref(),
        env::var_os("HOME").as_deref(),
    )
}

/// my-mail's data directory from the values of `XDG_DATA_HOME` and `HOME` (`None` when unset).
///
/// The specification's rules: `XDG_DATA_HOME` is used when it is set to an absolute path; when it
/// is unset, empty or relative ("an implementation should consider the path invalid and ignore
/// it"), the default `$HOME/.local/share` is used, which needs `HOME` to be an absolute path.
///
/// # Errors
///
/// [`StoreError::NoDataDirectory`] when `XDG_DATA_HOME` is not usable and `HOME` is unset, empty
/// or relative.
pub fn data_directory_from(
    xdg_data_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, StoreError> {
    let base = match xdg_data_home.map(Path::new) {
        Some(data_home) if data_home.is_absolute() => data_home.to_path_buf(),
        _ => match home.map(Path::new) {
            Some(home) if home.is_absolute() => home.join(".local").join("share"),
            _ => return Err(StoreError::NoDataDirectory),
        },
    };
    Ok(base.join(DATA_DIRECTORY_NAME))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    use super::*;

    fn resolve(xdg: Option<&str>, home: Option<&str>) -> Result<PathBuf, StoreError> {
        data_directory_from(xdg.map(OsStr::new), home.map(OsStr::new))
    }

    #[test]
    fn an_absolute_xdg_data_home_wins() {
        assert_eq!(
            resolve(Some("/data/home"), Some("/home/user")).unwrap(),
            PathBuf::from("/data/home/my-mail")
        );
        assert_eq!(
            resolve(Some("/data/home"), None).unwrap(),
            PathBuf::from("/data/home/my-mail")
        );
    }

    #[test]
    fn an_unset_empty_or_relative_xdg_data_home_falls_back_to_home() {
        for xdg in [
            None,
            Some(""),
            Some("relative/data"),
            Some("./data"),
            Some("~/data"),
        ] {
            assert_eq!(
                resolve(xdg, Some("/home/user")).unwrap(),
                PathBuf::from("/home/user/.local/share/my-mail"),
                "{xdg:?}"
            );
        }
    }

    #[test]
    fn without_a_usable_home_there_is_no_data_directory() {
        for home in [None, Some(""), Some("relative/home")] {
            for xdg in [None, Some(""), Some("relative")] {
                assert!(
                    matches!(resolve(xdg, home), Err(StoreError::NoDataDirectory)),
                    "{xdg:?} {home:?}"
                );
            }
        }
    }

    #[test]
    fn paths_need_not_be_utf8() {
        let xdg = OsString::from_vec(b"/data/\xff\xfe".to_vec());
        let resolved = data_directory_from(Some(&xdg), None).unwrap();
        assert_eq!(
            resolved.into_os_string().into_vec(),
            b"/data/\xff\xfe/my-mail".to_vec()
        );
    }

    #[test]
    fn the_process_environment_gives_an_absolute_directory_or_says_why_not() {
        // The test runner's own environment: whatever it is, the answer follows the same rules.
        let expected = data_directory_from(
            env::var_os("XDG_DATA_HOME").as_deref(),
            env::var_os("HOME").as_deref(),
        );
        match (default_data_directory(), expected) {
            (Ok(found), Ok(expected)) => {
                assert_eq!(found, expected);
                assert!(found.is_absolute());
                assert!(found.ends_with(DATA_DIRECTORY_NAME));
            }
            (Err(StoreError::NoDataDirectory), Err(StoreError::NoDataDirectory)) => {}
            (found, expected) => panic!("{found:?} != {expected:?}"),
        }
    }
}
