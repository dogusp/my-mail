//! Several languages at once: which words of a paragraph are wrong, and what was meant.

use std::collections::HashMap;
use std::sync::Arc;

use crate::dictionary::{Dictionary, is_cut};
use crate::personal::PersonalWords;
use crate::text::words;

/// A paragraph with at least this many words, more than half of them unknown, is in a language
/// that is not on. Lines under all of it would help nobody.
const ENOUGH_WORDS: usize = 8;

/// The verdicts that are remembered. A long mail has some thousand different words.
const MOST_VERDICTS: usize = 20_000;

/// The suggestions a menu shows.
const MOST_SUGGESTIONS: usize = 5;

/// Which languages know a word: a bit for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// No language that is on has its letters.
    Foreign,
    Known(u8),
}

/// The languages that are on.
#[derive(Debug)]
pub(crate) struct Checker {
    dictionaries: Vec<Dictionary>,
    words: Arc<PersonalWords>,
    verdicts: HashMap<Box<str>, Verdict>,
}

impl Checker {
    pub(crate) fn new(dictionaries: Vec<Dictionary>, words: Arc<PersonalWords>) -> Self {
        Self {
            dictionaries,
            words,
            verdicts: HashMap::new(),
        }
    }

    /// The places and lengths of the wrong words in a paragraph.
    pub(crate) fn wrong(&mut self, paragraph: &str) -> Vec<(usize, usize)> {
        let mut wrong = Vec::new();
        let mut checked = 0;
        let mut unknown = 0;
        for word in words(paragraph) {
            let verdict = self.verdict(&word.text);
            if verdict == Verdict::Foreign {
                continue;
            }
            checked += 1;
            if verdict == Verdict::Known(0) {
                unknown += 1;
                if !self.words.know(&word.text) {
                    wrong.push((word.start, word.length));
                }
            }
        }
        if checked >= ENOUGH_WORDS && unknown * 2 > checked {
            wrong.clear();
        }
        wrong
    }

    /// What was meant by a wrong word: in the language of its paragraph first.
    pub(crate) fn suggestions(&mut self, word: &str, paragraph: &str) -> Vec<String> {
        // `Istanbul'da`: the name is wrong, not its suffix.
        let (stem, suffix) = match self.name_and_suffix(word) {
            Some((stem, _)) if !self.is_known(stem) => word.split_at(stem.len()),
            _ => (word, ""),
        };
        let mut all: Vec<(usize, String)> = Vec::new();
        for index in self.by_use(paragraph) {
            let own = self.dictionaries[index].suggestions(stem);
            for (place, suggestion) in own.iter().enumerate() {
                // Two words in front of whole ones that are near stand in the dictionary's table of
                // common mistakes ("alot").
                let is_common = place == 0
                    && is_cut(suggestion)
                    && own
                        .get(1)
                        .is_some_and(|next| !is_cut(next) && Dictionary::distance(stem, next) <= 2);
                let distance = if is_common {
                    0
                } else {
                    Dictionary::distance(stem, suggestion)
                };
                let suggestion = format!("{suggestion}{suffix}");
                if all.iter().all(|(_, other)| *other != suggestion) {
                    all.push((distance, suggestion));
                }
            }
        }
        // Each language has its best first, but what is best in one may be far off in another.
        all.sort_by_key(|(distance, _)| *distance);
        all.truncate(MOST_SUGGESTIONS);
        all.into_iter().map(|(_, suggestion)| suggestion).collect()
    }

    /// The languages, the one that knows most of the paragraph's words first.
    fn by_use(&mut self, paragraph: &str) -> Vec<usize> {
        let mut known = vec![0_usize; self.dictionaries.len()];
        for word in words(paragraph) {
            if let Verdict::Known(languages) = self.verdict(&word.text) {
                for (index, count) in known.iter_mut().enumerate() {
                    *count += usize::from(languages >> index & 1 == 1);
                }
            }
        }
        let mut order: Vec<usize> = (0..known.len()).collect();
        order.sort_by_key(|index| std::cmp::Reverse(known[*index]));
        order
    }

    fn is_known(&mut self, word: &str) -> bool {
        self.verdict(word) != Verdict::Known(0) || self.words.know(word)
    }

    /// A name and its suffix, as Turkish parts them; `None` when no Turkic language is on.
    fn name_and_suffix<'a>(&self, word: &'a str) -> Option<(&'a str, &'a str)> {
        let (stem, suffix) = word.split_once('\'')?;
        (self.dictionaries.iter().any(Dictionary::is_turkic)
            && !stem.is_empty()
            && !suffix.contains('\''))
        .then_some((stem, suffix))
    }

    fn verdict(&mut self, word: &str) -> Verdict {
        if let Some(verdict) = self.verdicts.get(word) {
            return *verdict;
        }
        let mut verdict = self.look_up(word);
        // Turkish suffixes go on names of any language: Outlook'ta.
        if verdict == Verdict::Known(0)
            && let Some((stem, _)) = self.name_and_suffix(word)
        {
            verdict = self.look_up(stem);
        }
        if self.verdicts.len() >= MOST_VERDICTS {
            self.verdicts.clear();
        }
        self.verdicts.insert(word.into(), verdict);
        verdict
    }

    fn look_up(&self, word: &str) -> Verdict {
        if !self.dictionaries.iter().any(|one| one.can_write(word)) {
            return Verdict::Foreign;
        }
        let known = self.dictionaries.iter().enumerate();
        Verdict::Known(known.fold(0, |known, (index, one)| {
            known | u8::from(one.knows(word)) << index
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictionary::tests::{english, turkish};

    fn both() -> Checker {
        Checker::new(vec![turkish(), english()], Arc::default())
    }

    fn wrong(checker: &mut Checker, text: &str) -> Vec<String> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let places = checker.wrong(text);
        let word = |(at, length): (usize, usize)| String::from_utf16(&units[at..at + length]);
        places
            .into_iter()
            .map(|place| word(place).unwrap())
            .collect()
    }

    #[test]
    fn a_word_is_right_in_any_language_that_is_on() {
        let mut checker = both();
        let text = "Meeting yarın, toplantıda; please recieve kitaplar and toplantıler";
        assert_eq!(wrong(&mut checker, text), ["recieve", "toplantıler"]);
        // Once more, from memory.
        assert_eq!(wrong(&mut checker, text), ["recieve", "toplantıler"]);
        let mut english = Checker::new(vec![english()], Arc::default());
        assert_eq!(wrong(&mut english, "kitaplar"), ["kitaplar"]);
        assert_eq!(
            wrong(&mut Checker::new(Vec::new(), Arc::default()), "teh"),
            [""; 0]
        );
    }

    #[test]
    fn names_are_known_with_their_turkish_suffixes() {
        let mut checker = both();
        assert_eq!(
            wrong(&mut checker, "İstanbul'da Ankara’dan London'a Istanbul'da"),
            ["Istanbul'da"]
        );
        let mut english = Checker::new(vec![english()], Arc::default());
        assert_eq!(wrong(&mut english, "London's London'a"), ["London'a"]);
    }

    #[test]
    fn other_scripts_and_other_languages_are_no_mistakes() {
        let mut checker = both();
        assert_eq!(wrong(&mut checker, "λόγος дом 会議 the"), [""; 0]);
        let german =
            "guten Tag, leider ist es so: wir haben das Treffen leider auf den Montag verschoben";
        assert_eq!(wrong(&mut checker, german), [""; 0]);
        // A short one cannot be told from mistakes.
        assert_eq!(wrong(&mut checker, "leider the"), ["leider"]);
    }

    #[test]
    fn the_users_words_are_right_at_once() {
        let words = Arc::new(PersonalWords::default());
        let mut checker = Checker::new(vec![english()], Arc::clone(&words));
        assert_eq!(
            wrong(&mut checker, "Teh teh standup"),
            ["Teh", "teh", "standup"]
        );
        words.add("standup").unwrap();
        words.ignore("teh");
        assert_eq!(wrong(&mut checker, "Teh teh standup"), [""; 0]);
    }

    #[test]
    fn suggestions_are_in_the_paragraphs_language_first() {
        let mut checker = both();
        let first = |checker: &mut Checker, word, text| checker.suggestions(word, text)[0].clone();
        assert_eq!(first(&mut checker, "saaat", "Yarın saaat bir"), "saat");
        assert_eq!(
            first(&mut checker, "ther", "We send ther letters and"),
            "the"
        );
        assert_eq!(
            first(&mut checker, "Istanbul'da", "Istanbul'da"),
            "İstanbul'da"
        );
        assert!(checker.suggestions("meetin", "the meetin").len() <= MOST_SUGGESTIONS);
        assert_eq!(checker.suggestions("qqqqqqqqqq", ""), [""; 0]);
    }

    #[test]
    fn the_nearest_suggestion_is_first() {
        let distance = Dictionary::distance;
        assert_eq!(distance("recieve", "receive"), 2);
        assert_eq!(distance("recieve", "reci eve"), 3);
        assert_eq!(distance("Toplanti", "Toplantı"), 1);
        assert_eq!(distance("Toplanti", "toplant"), 2);
        assert!(distance("Toplanti", "Plantation") > 4);
        assert_eq!(distance("", "a"), 2);
        assert_eq!(distance("a", ""), 2);

        let mut checker = both();
        assert_eq!(
            checker.suggestions("alot", "thank you alot")[..2],
            ["a lot", "lot"]
        );
    }

    #[test]
    fn the_memory_of_verdicts_has_an_end() {
        let mut checker = both();
        for number in 0..MOST_VERDICTS + 10 {
            let word: String = number
                .to_string()
                .bytes()
                .map(|b| char::from(b + 49))
                .collect();
            checker.verdict(&word);
        }
        assert!(checker.verdicts.len() <= MOST_VERDICTS);
    }
}
