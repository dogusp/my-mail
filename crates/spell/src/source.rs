//! Where dictionaries come from, and which of them are for this user.

use std::collections::HashSet;

use crate::dictionary::{Dictionary, DictionaryError};

/// The most languages that are on at once. Each takes memory, and each more lets more mistakes
/// through: a wrong word in one is often a right one in another.
pub const MOST_LANGUAGES: usize = 4;

/// With no more languages than this installed, someone chose them: all are on.
const ALL_WHEN_FEW: usize = 3;

/// The longest name a dictionary can have (`ca_ES_valencia` has 14 bytes).
const LONGEST_NAME: usize = 24;

/// The dictionaries there are: Hunspell's files, or the system's own. It works on the thread that checks.
pub trait Source: Send {
    /// Looks for them, by name.
    fn find(&mut self) -> Vec<Found>;

    /// Reads the one that was found under `name`.
    ///
    /// # Errors
    ///
    /// When it cannot be used, or is not there.
    fn read(&self, name: &str) -> Result<Dictionary, DictionaryError>;
}

/// A dictionary on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its name, which is its language: `tr_TR`.
    pub name: String,
    /// Other names of the same one: British English is installed for `en_IE` too.
    pub aliases: Vec<String>,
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

/// Whether it is the name of a language: `tr_TR`, `de_DE_frami`, `eo`.
pub(crate) fn is_name(name: &str) -> bool {
    name.len() <= LONGEST_NAME
        && (2..=3).contains(&language(name).len())
        && language(name).bytes().all(|b| b.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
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
    use super::*;

    fn installed(names: &[&str]) -> Vec<Found> {
        let one = |name: &&str| Found {
            name: (*name).to_owned(),
            aliases: if *name == "en_GB" {
                vec!["en_IE".into()]
            } else {
                Vec::new()
            },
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
}
