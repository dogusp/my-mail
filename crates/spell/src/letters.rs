//! The letters a language is written with, where the system has the words and does not say: Unicode's lists of them. A
//! word in other letters is of another language and no mistake.

use icu_locale::exemplar_chars::{ExemplarCharacters, ExemplarCharactersBorrowed};
use icu_locale::{DataLocale, Locale};

use crate::source::is_name;

/// A language's letters.
#[derive(Debug)]
pub(crate) struct Letters {
    /// Those of its own words, then those of words it has borrowed (`é` in English).
    lists: Vec<ExemplarCharacters>,
}

impl Letters {
    /// Those of a language: `pt_BR`.
    pub(crate) fn of(name: &str) -> Self {
        let Ok(locale) = Locale::try_from_str(&name.replace('_', "-")) else {
            return Self { lists: Vec::new() };
        };
        let locale = DataLocale::from(locale);
        // The lists are compiled in, so nothing but an unknown language fails.
        let lists = [
            ExemplarCharacters::try_new_main(&locale),
            ExemplarCharacters::try_new_auxiliary(&locale),
        ];
        Self {
            lists: lists
                .into_iter()
                .flatten()
                .map(ExemplarCharactersBorrowed::static_to_owned)
                .collect(),
        }
    }

    /// Whether one of them is `letter`, in lower case. A language whose letters are not known has all.
    pub(crate) fn contain(&self, letter: char) -> bool {
        let mut lists = self.lists.iter().map(ExemplarCharacters::as_borrowed);
        lists.clone().all(|list| list.size() == 0) || lists.any(|list| list.contains(letter))
    }
}

/// Our name for a language that the system writes as `tr-TR`; none for what is no language.
pub(crate) fn name_of(tag: &str) -> Option<String> {
    let name = tag.replace('-', "_");
    is_name(&name).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(name: &str, text: &str) -> bool {
        let letters = Letters::of(name);
        text.chars().all(|letter| letters.contain(letter))
    }

    #[test]
    fn a_language_has_its_own_letters() {
        for (name, own, foreign) in [
            ("en_US", "naïvecafé", "ş"),
            ("en_GB", "meeting", "ğ"),
            ("en", "meeting", "λ"),
            ("tr_TR", "toplantığşçöüi", "ж"),
            ("de_DE", "straßeäöü", "ж"),
            ("el_GR", "λόγος", "a"),
            ("ru", "встреча", "a"),
            ("uk_UA", "їжак", "a"),
            ("sr_Latn_RS", "čćžšđ", "ж"),
            ("sr_Cyrl_RS", "жђ", "č"),
            ("pt_BR", "reunião", "ж"),
            ("nb_NO", "møte", "ж"),
            ("he_IL", "שלום", "a"),
        ] {
            assert!(write(name, own), "{name}");
            assert!(!write(name, foreign), "{name}");
        }
    }

    #[test]
    fn an_unknown_language_has_every_letter() {
        assert!(write("xx_XX", "aжλ"));
        assert!(write("no language", "aжλ"));
    }

    #[test]
    fn the_systems_tags_become_our_names() {
        assert_eq!(name_of("tr-TR").as_deref(), Some("tr_TR"));
        assert_eq!(name_of("sr-Latn-RS").as_deref(), Some("sr_Latn_RS"));
        assert_eq!(name_of("en").as_deref(), Some("en"));
        for other in ["", "x", "Multilingual", "de-DE_phoneb!"] {
            assert_eq!(name_of(other), None, "{other}");
        }
    }
}
