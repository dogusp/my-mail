//! The Hunspell dictionaries on this computer.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use crate::dictionary::{Dictionary, DictionaryError};
use crate::hunspell::Hunspell;
use crate::source::{Found, Source, is_name};

/// The two files of a dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// The file with its rules.
    pub(crate) affixes: PathBuf,
    /// The file with its words.
    pub(crate) words: PathBuf,
}

/// The Hunspell dictionaries in some folders.
#[derive(Debug)]
pub struct HunspellFiles {
    directories: Vec<PathBuf>,
    places: HashMap<String, Place>,
}

impl HunspellFiles {
    /// Those in `directories`; of two with one name the first is taken.
    #[must_use]
    pub fn new(directories: Vec<PathBuf>) -> Self {
        Self {
            directories,
            places: HashMap::new(),
        }
    }
}

impl Source for HunspellFiles {
    fn find(&mut self) -> Vec<Found> {
        let (found, places): (Vec<_>, Vec<_>) = find(&self.directories).into_iter().unzip();
        let names = found.iter().map(|one| one.name.clone());
        self.places = names.zip(places).collect();
        found
    }

    fn read(&self, name: &str) -> Result<Dictionary, DictionaryError> {
        let place = self.places.get(name).ok_or(ErrorKind::NotFound);
        let words = Hunspell::read(place.map_err(io::Error::from)?)?;
        Ok(Dictionary::new(name, words))
    }
}

/// Where dictionaries are installed, the user's own first: `$DICPATH` as Hunspell reads it, and
/// the `hunspell` folders of the freedesktop data directories. In the Flatpak these are the
/// runtime's and its languages'.
#[must_use]
pub fn standard_directories() -> Vec<PathBuf> {
    directories(|name| env::var_os(name))
}

fn directories(variable: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let list = |name| variable(name).filter(|value| !value.is_empty());
    let mut data = Vec::new();
    data.extend(match list("XDG_DATA_HOME") {
        Some(home) => Some(PathBuf::from(home)),
        None => list("HOME").map(|home| PathBuf::from(home).join(".local/share")),
    });
    let shared = list("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    data.extend(env::split_paths(&shared));
    data.push("/usr/share".into());

    let mut all: Vec<PathBuf> = list("DICPATH")
        .map(|paths| env::split_paths(&paths).collect())
        .unwrap_or_default();
    all.extend(data.iter().map(|folder| folder.join("hunspell")));
    all.push("/usr/share/myspell".into());
    all.push("/usr/share/myspell/dicts".into());
    let mut seen = HashSet::new();
    all.retain(|folder| folder.is_absolute() && seen.insert(folder.clone()));
    all
}

/// The dictionaries in `directories`, by name. A folder that is not there has none, and links that lead nowhere are passed over: the Flatpak runtime has
/// one for every language that is not installed.
fn find(directories: &[PathBuf]) -> Vec<(Found, Place)> {
    let mut names = BTreeMap::new();
    for directory in directories {
        let Ok(entries) = directory.read_dir() else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_stem().and_then(|name| name.to_str());
            if path.extension().is_some_and(|kind| kind == "dic")
                && let Some(name) = name.filter(|name| is_name(name))
                && !names.contains_key(name)
                && let Some(files) = files(&path)
            {
                names.insert(name.to_owned(), files);
            }
        }
    }

    // One for each pair of files, under the files' own name where that is one of theirs.
    let mut found: Vec<(Found, Place)> = Vec::new();
    for (name, place) in names {
        if let Some((known, _)) = found
            .iter_mut()
            .find(|(_, other)| other.words == place.words)
        {
            let own = place
                .words
                .file_stem()
                .is_some_and(|stem| stem == name.as_str());
            let alias = if own {
                std::mem::replace(&mut known.name, name)
            } else {
                name
            };
            known.aliases.push(alias);
        } else {
            let aliases = Vec::new();
            found.push((Found { name, aliases }, place));
        }
    }
    found.sort_by(|(a, _), (b, _)| a.name.cmp(&b.name));
    found
}

fn files(words: &Path) -> Option<Place> {
    let real = |path: &Path| path.canonicalize().ok().filter(|path| path.is_file());
    Some(Place {
        affixes: real(&words.with_extension("aff"))?,
        words: real(words)?,
    })
}

/// The languages the desktop is set to, in its order: what it is shown in, then those of its
/// formats. Someone who has an English desktop with Turkish dates writes both.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
#[must_use]
pub(crate) fn desktop_languages() -> Vec<String> {
    locales(|name| env::var(name).ok())
}

fn locales(variable: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    let mut add = |value: &str| {
        // `tr_TR.UTF-8@euro`
        let name = value.split(['.', '@']).next().unwrap_or_default();
        if is_name(name) && !all.iter().any(|known| known == name) {
            all.push(name.to_owned());
        }
    };
    for value in variable("LANGUAGE").unwrap_or_default().split(':') {
        add(value);
    }
    for name in [
        "LC_ALL",
        "LC_MESSAGES",
        "LANG",
        "LC_CTYPE",
        "LC_TIME",
        "LC_NUMERIC",
        "LC_MONETARY",
        "LC_PAPER",
    ] {
        add(&variable(name).unwrap_or_default());
    }
    all
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn put(folder: &Path, name: &str) {
        fs::write(folder.join(format!("{name}.aff")), "SET UTF-8\n").unwrap();
        fs::write(folder.join(format!("{name}.dic")), "1\nword\n").unwrap();
    }

    /// Linux has links to a dictionary for each further region; on Windows only an administrator may make any.
    #[cfg(unix)]
    fn link(folder: &Path, name: &str, target: &str) {
        for kind in ["aff", "dic"] {
            std::os::unix::fs::symlink(
                format!("{target}.{kind}"),
                folder.join(format!("{name}.{kind}")),
            )
            .unwrap();
        }
    }

    fn names(found: &[(Found, Place)]) -> Vec<&str> {
        found.iter().map(|(one, _)| one.name.as_str()).collect()
    }

    #[test]
    fn dictionaries_are_found_once_under_their_own_name() {
        let own = tempfile::tempdir().unwrap();
        let system = tempfile::tempdir().unwrap();
        put(own.path(), "tr_TR");
        for name in ["tr_TR", "en_GB", "en_US"] {
            put(system.path(), name);
        }
        // No rules, no language, and no dictionary at all.
        fs::write(system.path().join("de_DE.dic"), "1\nWort\n").unwrap();
        put(system.path(), "hyph_tr_TR");
        put(system.path(), "README");
        fs::create_dir(system.path().join("es_ES.dic")).unwrap();

        let folders = [
            own.path().to_owned(),
            "/nowhere/at/all".into(),
            system.path().to_owned(),
        ];
        let found = find(&folders);
        assert_eq!(names(&found), ["en_GB", "en_US", "tr_TR"]);
        assert!(
            found[2]
                .1
                .words
                .starts_with(own.path().canonicalize().unwrap())
        );
        assert_eq!(found[2].0.language(), "tr");
        assert_eq!(find(&[]), []);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_other_names_and_those_that_lead_nowhere_are_nothing() {
        let folder = tempfile::tempdir().unwrap();
        put(folder.path(), "en_GB");
        link(folder.path(), "en_AG", "en_GB");
        link(folder.path(), "en_IE", "en_GB");
        // Not installed: the Flatpak runtime's link is there all the same.
        link(folder.path(), "fr_FR", "../locale/fr/hunspell/fr_FR");
        let found = find(&[folder.path().to_owned()]);
        assert_eq!(names(&found), ["en_GB"]);
        assert_eq!(found[0].0.aliases, ["en_AG", "en_IE"]);
    }

    #[test]
    fn the_desktops_languages_come_from_its_locale() {
        let read = |values: &[(&str, &str)]| {
            locales(|name| {
                let value = values.iter().find(|(key, _)| *key == name)?.1;
                Some(value.to_owned())
            })
        };
        let formats = [
            ("LANG", "en_US.UTF-8"),
            ("LC_TIME", "tr_TR.UTF-8"),
            ("LC_PAPER", "tr_TR@x"),
        ];
        assert_eq!(read(&formats), ["en_US", "tr_TR"]);
        let list = [
            ("LANGUAGE", "tr:en_GB:"),
            ("LC_ALL", "C.UTF-8"),
            ("LANG", "POSIX"),
        ];
        assert_eq!(read(&list), ["tr", "en_GB"]);
        assert_eq!(read(&[]), [""; 0]);
    }

    /// Paths and lists of them are written otherwise on Windows, which has no such directories.
    #[cfg(unix)]
    #[test]
    fn the_folders_follow_the_freedesktop_directories() {
        let read = |values: &'static [(&str, &str)]| {
            directories(|name| {
                let value = values.iter().find(|(key, _)| *key == name)?.1;
                Some(value.into())
            })
        };
        let plain = [
            "/home/alex/.local/share/hunspell",
            "/usr/local/share/hunspell",
            "/usr/share/hunspell",
            "/usr/share/myspell",
            "/usr/share/myspell/dicts",
        ];
        assert_eq!(read(&[("HOME", "/home/alex")]), plain.map(PathBuf::from));
        let set = read(&[
            ("DICPATH", "/own:relative"),
            ("XDG_DATA_HOME", "/data"),
            ("XDG_DATA_DIRS", "/app/share:/usr/share"),
        ]);
        let first = [
            "/own",
            "/data/hunspell",
            "/app/share/hunspell",
            "/usr/share/hunspell",
        ];
        assert_eq!(set[..4], first.map(PathBuf::from));
        assert_eq!(set.len(), 6);
    }
}
