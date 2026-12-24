//! Windows and macOS: the system's own spell checker, in the languages it has. What a word is, the Turkish letters and
//! the user's own words stay ours, as on Linux.

use std::collections::BTreeMap;

use my_mail_system::speller;

use crate::dictionary::{Dictionary, DictionaryError, Lexicon};
use crate::letters::{Letters, name_of};
use crate::source::{Found, Source};

/// The dictionaries of this computer.
#[must_use]
pub fn of_this_computer() -> impl Source + 'static {
    System::default()
}

/// The languages the user has chosen in the system, in their order, then that of its formats.
#[must_use]
pub fn desktop_languages() -> Vec<String> {
    let mut all = Vec::new();
    for tag in speller::preferred_languages() {
        if let Some(name) = name_of(&tag)
            && !all.contains(&name)
        {
            all.push(name);
        }
    }
    all
}

/// The languages by our name of them, with the system's.
#[derive(Debug, Default)]
struct System {
    tags: BTreeMap<String, String>,
}

impl Source for System {
    fn find(&mut self) -> Vec<Found> {
        match speller::Speller::open().and_then(|speller| speller.languages()) {
            Ok(tags) => {
                let named = tags
                    .into_iter()
                    .filter_map(|tag| Some((name_of(&tag)?, tag)));
                self.tags = named.collect();
            }
            Err(error) => {
                tracing::warn!(%error, "spelling is not checked");
                self.tags.clear();
            }
        }
        let found = |name: &String| Found {
            name: name.clone(),
            aliases: Vec::new(),
        };
        self.tags.keys().map(found).collect()
    }

    fn read(&self, name: &str) -> Result<Dictionary, DictionaryError> {
        let failed = |error: speller::NoSpeller| DictionaryError::System(error.to_string());
        let tag = self
            .tags
            .get(name)
            .ok_or(speller::NoSpeller::NoSuchLanguage);
        let speller = speller::Speller::open().map_err(failed)?;
        let words = tag.and_then(|tag| speller.words(tag)).map_err(failed)?;
        let letters = Letters::of(name);
        Ok(Dictionary::new(name, SystemWords { words, letters }))
    }
}

struct SystemWords {
    words: speller::Words,
    letters: Letters,
}

impl Lexicon for SystemWords {
    fn most_variants(&self) -> usize {
        // Each is a question to another process, and a menu waits for the answer.
        256
    }

    fn has_letter(&self, letter: char) -> bool {
        self.letters.contain(letter)
    }

    fn has_word(&self, word: &str) -> bool {
        self.words.knows(word)
    }

    fn suggest(&self, word: &str) -> Vec<String> {
        self.words.suggestions(word)
    }
}
