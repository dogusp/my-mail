//! One language: whether a word is one of its own, and suggestions, from whatever knows its words.

use std::fmt;
use std::io;

/// How many suggestions a dictionary gives.
const MOST_SUGGESTIONS: usize = 16;

/// Letters that are typed for each other in Turkish, on a keyboard without the second.
const TURKISH_PAIRS: [(char, char); 6] = [
    ('i', 'ı'),
    ('s', 'ş'),
    ('c', 'ç'),
    ('g', 'ğ'),
    ('u', 'ü'),
    ('o', 'ö'),
];

/// Why a dictionary cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum DictionaryError {
    /// A file cannot be read.
    #[error("a file of the dictionary cannot be read")]
    Read(#[from] io::Error),
    /// A file is larger than any dictionary's.
    #[error("a file of the dictionary is too large")]
    TooLarge,
    /// The files are in an encoding that is not known.
    #[error("the dictionary is in an unknown encoding")]
    Encoding,
    /// The files are no dictionary.
    #[error("the dictionary is damaged: {0}")]
    Damaged(String),
    /// The system does not give it.
    #[error("the system does not give the dictionary: {0}")]
    System(String),
}

/// What knows the words of one language: Hunspell's files, or the system.
pub(crate) trait Lexicon {
    /// How many spellings with Turkish letters are tried for a word written without them.
    fn most_variants(&self) -> usize;

    /// Whether the language is written with this letter, which is in lower case.
    fn has_letter(&self, letter: char) -> bool;

    /// Whether it is a word of the language. What cannot be judged is one.
    fn has_word(&self, word: &str) -> bool;

    /// What may have been meant by a word that is none, the likeliest first.
    fn suggest(&self, word: &str) -> Vec<String>;
}

/// The words of one language.
pub struct Dictionary {
    name: String,
    lexicon: Box<dyn Lexicon>,
    turkic: bool,
}

impl fmt::Debug for Dictionary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Dictionary")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Whether a suggestion is two words, which what was written could be cut into.
pub(crate) fn is_cut(suggestion: &str) -> bool {
    suggestion.contains([' ', '-'])
}

impl Dictionary {
    pub(crate) fn new(name: &str, lexicon: impl Lexicon + 'static) -> Self {
        Self {
            name: name.to_owned(),
            lexicon: Box::new(lexicon),
            turkic: matches!(crate::source::language(name), "tr" | "az" | "crh"),
        }
    }

    /// Its name: `tr_TR`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the language is written with the two i's, and ends names with an apostrophe.
    pub(crate) fn is_turkic(&self) -> bool {
        self.turkic
    }

    /// Whether the language has all of a word's letters. A Greek word is no mistake in English.
    #[must_use]
    pub fn can_write(&self, word: &str) -> bool {
        word.chars()
            .filter(|c| c.is_alphabetic())
            .all(|c| self.lexicon.has_letter(self.lower(c)))
    }

    /// Whether it is a word of the language.
    #[must_use]
    pub fn knows(&self, word: &str) -> bool {
        !word.is_empty() && self.lexicon.has_word(word)
    }

    /// What may have been meant by a word that is none, the likeliest first.
    #[must_use]
    pub fn suggestions(&self, word: &str) -> Vec<String> {
        let mut all = if self.turkic {
            self.with_turkish_letters(word)
        } else {
            Vec::new()
        };
        for other in self.lexicon.suggest(word) {
            if !all.contains(&other) {
                all.push(other);
            }
        }
        all.truncate(MOST_SUGGESTIONS);
        all
    }

    fn lower(&self, c: char) -> char {
        match c {
            'I' if self.turkic => 'ı',
            'İ' => 'i',
            _ => c.to_lowercase().next().unwrap_or(c),
        }
    }

    /// `word` with its first letter as a capital, in this language.
    fn capitalised(&self, word: &str) -> String {
        let mut rest = word.chars();
        let Some(first) = rest.next() else {
            return String::new();
        };
        let mut all = if self.turkic && first == 'i' {
            "İ".to_owned()
        } else {
            first.to_uppercase().collect()
        };
        all.push_str(rest.as_str());
        all
    }

    /// How far a suggestion is from what was written: 2 for each letter that is missing, too many,
    /// another one or swapped with its neighbour, 1 for the other of a Turkish pair. Two words it could
    /// be cut into come after whole ones that are as near.
    pub(crate) fn distance(written: &str, meant: &str) -> usize {
        let letters = |word: &str| word.to_lowercase().chars().collect::<Vec<char>>();
        let (from, to) = (letters(written), letters(meant));
        let pair = |a: char, b: char| {
            TURKISH_PAIRS
                .into_iter()
                .any(|(one, other)| (a, b) == (one, other) || (b, a) == (one, other))
        };
        let mut before: Vec<usize> = Vec::new();
        let mut last: Vec<usize> = (0..=to.len()).map(|n| 2 * n).collect();
        for (row, &a) in from.iter().enumerate() {
            let mut now = vec![2 * (row + 1)];
            for (column, &b) in to.iter().enumerate() {
                let change = match () {
                    () if a == b => 0,
                    () if pair(a, b) => 1,
                    () => 2,
                };
                let mut best = (last[column] + change)
                    .min(last[column + 1] + 2)
                    .min(now[column] + 2);
                if row > 0 && column > 0 && a == to[column - 1] && from[row - 1] == b {
                    best = best.min(before[column - 1] + 2);
                }
                now.push(best);
            }
            before = std::mem::replace(&mut last, now);
        }
        last[to.len()] + usize::from(is_cut(meant))
    }

    /// The words `word` is when some of its letters are the other of their Turkish pair, those with
    /// the fewest changes first. Hunspell ranks "toplant" before "toplantı" for "toplanti".
    fn with_turkish_letters(&self, word: &str) -> Vec<String> {
        let capital = word.chars().next().is_some_and(char::is_uppercase);
        let letters: Vec<char> = word.chars().map(|c| self.lower(c)).collect();
        let other = |c: char| {
            TURKISH_PAIRS
                .into_iter()
                .find_map(|(a, b)| (c == a).then_some(b).or_else(|| (c == b).then_some(a)))
        };
        // Whoever has no Turkish letters writes "Istanbul": as it stands, it has a dotless i.
        let places: Vec<(usize, char)> = letters
            .iter()
            .enumerate()
            .filter_map(|(at, c)| Some((at, other(*c)?)))
            .collect();

        let most = self.lexicon.most_variants();
        let mut words = Vec::new();
        let mut tried = 0;
        // Each spelling with one more change, made from those before it by changing a later letter.
        let mut spellings = vec![(letters, 0)];
        while !spellings.is_empty() && tried < most {
            let mut next = Vec::new();
            for (letters, from) in &spellings {
                for (index, (at, letter)) in places.iter().enumerate().skip(*from) {
                    if tried == most {
                        break;
                    }
                    tried += 1;
                    let mut changed = letters.clone();
                    changed[*at] = *letter;
                    let spelling: String = changed.iter().collect();
                    let name = self.capitalised(&spelling);
                    if self.knows(&spelling) {
                        words.push(if capital { name } else { spelling });
                    } else if self.knows(&name) {
                        words.push(name);
                    }
                    next.push((changed, index + 1));
                }
            }
            spellings = next;
        }
        words
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::hunspell::Hunspell;

    /// A small Turkish dictionary, with a flag 0 and suffixes as the real one has them.
    pub(crate) fn turkish() -> Dictionary {
        let affixes = include_str!("../tests/dictionaries/tr_TR.aff");
        let words = include_str!("../tests/dictionaries/tr_TR.dic");
        Hunspell::parse(affixes, words)
            .map(|words| Dictionary::new("tr_TR", words))
            .unwrap()
    }

    /// A small English one.
    pub(crate) fn english() -> Dictionary {
        let affixes = include_str!("../tests/dictionaries/en_US.aff");
        let words = include_str!("../tests/dictionaries/en_US.dic");
        Hunspell::parse(affixes, words)
            .map(|words| Dictionary::new("en_US", words))
            .unwrap()
    }

    #[test]
    fn turkish_words_are_known_with_their_suffixes() {
        let turkish = turkish();
        for word in [
            "toplantı",
            "toplantıda",
            "toplantılar",
            "toplantılarda",
            "kitap",
            "kitaplar",
            "İyi",
            "iyi",
            "ışık",
            "Işık",
            "İstanbul",
            "değil",
        ] {
            assert!(turkish.knows(word), "{word}");
        }
        for word in [
            "toplanti",
            "toplantıler",
            "Iyi",
            "ıyi",
            "işık",
            "İşık",
            "degil",
            "istanbul",
            "",
        ] {
            assert!(!turkish.knows(word), "{word}");
        }
    }

    #[test]
    fn turkish_letters_come_first_among_the_suggestions() {
        let turkish = turkish();
        for (written, meant) in [
            ("toplanti", "toplantı"),
            ("Toplanti", "Toplantı"),
            ("degil", "değil"),
            ("istanbul", "İstanbul"),
            ("Istanbul", "İstanbul"),
            ("isik", "ışık"),
            ("Iyi", "İyi"),
            ("ıyi", "iyi"),
        ] {
            let suggestions = turkish.suggestions(written);
            assert_eq!(
                suggestions.first().map(String::as_str),
                Some(meant),
                "{written}"
            );
        }
        assert!(turkish.suggestions("kitab").contains(&"kitap".to_owned()));
        // As many letters as can be: it ends, and finds nothing.
        assert_eq!(turkish.suggestions(&"iscguo".repeat(8)), [""; 0]);
    }

    #[test]
    fn english_words_are_known_with_their_endings() {
        let english = english();
        for word in [
            "meeting", "meetings", "Meeting", "don't", "receive", "received",
        ] {
            assert!(english.knows(word), "{word}");
        }
        assert!(!english.knows("recieve"));
        assert!(
            english
                .suggestions("recieve")
                .contains(&"receive".to_owned())
        );
        assert!(
            english
                .suggestions("Recieve")
                .contains(&"Receive".to_owned())
        );
    }

    #[test]
    fn a_language_has_its_own_letters() {
        assert!(english().can_write("Meeting"));
        assert!(!english().can_write("λόγος"));
        assert!(!english().can_write("değil"));
        assert!(turkish().can_write("Işık"));
        assert!(!turkish().can_write("wax"));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn any_word_gets_an_answer(word in "[a-zA-ZğıİşçöüIŞ']{1,20}|\\PC{1,12}") {
            for dictionary in [turkish(), english()] {
                if !dictionary.knows(&word) {
                    prop_assert!(dictionary.suggestions(&word).len() <= MOST_SUGGESTIONS);
                }
            }
        }
    }
}
