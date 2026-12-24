//! The dictionaries on this computer, and which of them are for this user.

use std::collections::{BTreeMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The most languages that are on at once. Each takes memory, and each more lets more mistakes
/// through: a wrong word in one is often a right one in another.
pub const MOST_LANGUAGES: usize = 4;

/// With no more languages than this installed, someone chose them: all are on.
const ALL_WHEN_FEW: usize = 3;

/// The longest name a dictionary can have (`ca_ES_valencia` has 14 bytes).
const LONGEST_NAME: usize = 24;

/// A dictionary on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its name, which is its language: `tr_TR`.
    pub name: String,
    /// Other names of the same files: British English is installed for `en_IE` too.
    pub aliases: Vec<String>,
    /// The file with its rules.
    pub affixes: PathBuf,
    /// The file with its words.
    pub words: PathBuf,
}

impl Found {
    /// The language without its region: `tr`.
    #[must_use]
    pub fn language(&self) -> &str {
        language(&self.name)
    }

    fn is_for(&self, locale: &str) -> bool {
        self.name == locale || self.aliases.iter().any(|alias| alias == locale)
    }
}

pub(crate) fn language(name: &str) -> &str {
    name.split(['_', '-']).next().unwrap_or(name)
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

/// The dictionaries in `directories`, by name; of two with one name the first is taken. A folder
/// that is not there has none, and links that lead nowhere are passed over: the Flatpak runtime has
/// one for every language that is not installed.
#[must_use]
pub fn find(directories: &[PathBuf]) -> Vec<Found> {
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
    let mut found: Vec<Found> = Vec::new();
    for (name, (affixes, words)) in names {
        if let Some(known) = found.iter_mut().find(|known| known.words == words) {
            let own = words.file_stem().is_some_and(|stem| stem == name.as_str());
            let alias = if own {
                std::mem::replace(&mut known.name, name)
            } else {
                name
            };
            known.aliases.push(alias);
        } else {
            found.push(Found {
                name,
                aliases: Vec::new(),
                affixes,
                words,
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn files(words: &Path) -> Option<(PathBuf, PathBuf)> {
    let real = |path: &Path| path.canonicalize().ok().filter(|path| path.is_file());
    Some((real(&words.with_extension("aff"))?, real(words)?))
}

/// Whether a file is named after a language: `tr_TR`, `de_DE_frami`, `eo`.
fn is_name(name: &str) -> bool {
    name.len() <= LONGEST_NAME
        && (2..=3).contains(&language(name).len())
        && language(name).bytes().all(|b| b.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The languages the desktop is set to, in its order: what it is shown in, then those of its
/// formats. Someone who has an English desktop with Turkish dates writes both.
#[must_use]
pub fn desktop_languages() -> Vec<String> {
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

/// The dictionaries that are on until the user chooses: those of the desktop's languages and
/// English, which mail is written in everywhere; all of them when only a few languages are
/// installed. One region of each language, the desktop's own if there is one.
#[must_use]
pub fn automatic(found: &[Found], desktop: &[String]) -> Vec<String> {
    let mut languages: Vec<&str> = Vec::new();
    let installed: HashSet<&str> = found.iter().map(Found::language).collect();
    let mut add = |wanted: &str| {
        if let Some(language) = installed.get(wanted)
            && !languages.contains(language)
        {
            languages.push(language);
        }
    };
    for locale in desktop {
        add(language(locale));
    }
    add("en");
    if installed.len() <= ALL_WHEN_FEW {
        for dictionary in found {
            add(dictionary.language());
        }
    }
    languages.truncate(MOST_LANGUAGES);

    let region = |language: &str| {
        let of_language = || found.iter().filter(|one| one.language() == language);
        let of_desktop = desktop
            .iter()
            .find_map(|locale| of_language().find(|one| one.is_for(locale)));
        let home = if language == "en" {
            "en_US".to_owned()
        } else {
            format!("{language}_{}", language.to_ascii_uppercase())
        };
        of_desktop
            .or_else(|| of_language().find(|one| one.is_for(&home)))
            .or_else(|| of_language().next())
            .map(|one| one.name.clone())
    };
    languages.into_iter().filter_map(region).collect()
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

    fn names(found: &[Found]) -> Vec<&str> {
        found.iter().map(|one| one.name.as_str()).collect()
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
                .words
                .starts_with(own.path().canonicalize().unwrap())
        );
        assert_eq!(found[2].language(), "tr");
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
        assert_eq!(found[0].aliases, ["en_AG", "en_IE"]);
    }

    fn installed(names: &[&str]) -> Vec<Found> {
        let one = |name: &&str| Found {
            name: (*name).to_owned(),
            aliases: if *name == "en_GB" {
                vec!["en_IE".into()]
            } else {
                Vec::new()
            },
            affixes: PathBuf::new(),
            words: PathBuf::new(),
        };
        names.iter().map(one).collect()
    }

    fn chosen(names: &[&str], desktop: &[&str]) -> Vec<String> {
        let desktop: Vec<String> = desktop.iter().map(|name| (*name).to_owned()).collect();
        automatic(&installed(names), &desktop)
    }

    #[test]
    fn the_desktops_languages_are_on_and_english() {
        let regions = ["en_AU", "en_GB", "en_US", "tr_TR"];
        assert_eq!(chosen(&regions, &["tr_TR"]), ["tr_TR", "en_US"]);
        assert_eq!(chosen(&regions, &["en_IE"]), ["en_GB", "tr_TR"]);
        assert_eq!(chosen(&regions, &["en_NZ", "tr_TR"]), ["en_US", "tr_TR"]);
        assert_eq!(chosen(&regions, &[]), ["en_US", "tr_TR"]);
        assert_eq!(chosen(&["de_AT", "de_DE"], &["fr_FR"]), ["de_DE"]);
        assert_eq!(chosen(&["pt_BR"], &[]), ["pt_BR"]);
        assert_eq!(chosen(&[], &["tr_TR"]), [""; 0]);

        // An office suite brought them all: only this user's.
        let all = ["cs_CZ", "da_DK", "de_DE", "en_US", "fr_FR", "tr_TR"];
        assert_eq!(chosen(&all, &["tr_TR"]), ["tr_TR", "en_US"]);
        assert_eq!(chosen(&all, &["ja_JP"]), ["en_US"]);
        let many = ["cs", "da", "de", "fr", "tr"];
        assert_eq!(chosen(&all, &many), ["cs_CZ", "da_DK", "de_DE", "fr_FR"]);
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
