//! One language: reading its Hunspell files, whether a word is one of its own, and suggestions.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use encoding_rs::{Encoding, UTF_8};

use crate::find::Found;

/// The largest file that is read. The largest dictionary known, Turkish, has 36 MiB of words.
const LARGEST_FILE: u64 = 96 << 20;

/// How many spellings with Turkish letters are tried for a word written without them.
const MOST_VARIANTS: usize = 2048;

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
}

/// The words of one language.
pub struct Dictionary {
    name: String,
    rules: spellbook::Dictionary,
    letters: HashSet<char>,
    turkic: bool,
}

impl std::fmt::Debug for Dictionary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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
    /// Reads a dictionary. It takes up to a second, and some hundred megabytes for its time.
    ///
    /// # Errors
    ///
    /// When a file cannot be read or is no dictionary.
    pub fn read(found: &Found) -> Result<Self, DictionaryError> {
        let affixes = read(&found.affixes)?;
        let encoding = encoding(&affixes)?;
        let affixes = decode(affixes, encoding);
        let words = decode(read(&found.words)?, encoding);
        Self::parse(&found.name, &affixes, &words)
    }

    /// Makes a dictionary of the text of its two files.
    ///
    /// # Errors
    ///
    /// When they are no dictionary.
    pub fn parse(name: &str, affixes: &str, words: &str) -> Result<Self, DictionaryError> {
        let (affixes, words) = without_flag_zero(affixes, words);
        let letters = letters_of(&affixes, &words);
        if letters.is_empty() {
            return Err(DictionaryError::Damaged("it has no words".to_owned()));
        }
        // The files are somebody else's and the parser is young: should it give up, only this
        // dictionary is lost.
        let rules = catch_unwind(|| spellbook::Dictionary::new(&affixes, &words))
            .map_err(|_| DictionaryError::Damaged("it cannot be parsed".to_owned()))?
            .map_err(|error| DictionaryError::Damaged(error.to_string()))?;
        Ok(Self {
            name: name.to_owned(),
            rules,
            letters,
            turkic: matches!(crate::find::language(name), "tr" | "az" | "crh"),
        })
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
            .all(|c| self.letters.contains(&self.lower(c)))
    }

    /// Whether it is a word of the language.
    #[must_use]
    pub fn knows(&self, word: &str) -> bool {
        !word.is_empty()
            && catch_unwind(AssertUnwindSafe(|| self.rules.check(word))).unwrap_or(true)
    }

    /// What may have been meant by a word that is none, the likeliest first.
    #[must_use]
    pub fn suggestions(&self, word: &str) -> Vec<String> {
        let mut all = if self.turkic {
            self.with_turkish_letters(word)
        } else {
            Vec::new()
        };
        let mut others = Vec::new();
        // Whatever it found before it gave up is still good.
        let _ = catch_unwind(AssertUnwindSafe(|| self.rules.suggest(word, &mut others)));
        for other in others {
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

        let mut words = Vec::new();
        let mut tried = 0;
        // Each spelling with one more change, made from those before it by changing a later letter.
        let mut spellings = vec![(letters, 0)];
        while !spellings.is_empty() && tried < MOST_VARIANTS {
            let mut next = Vec::new();
            for (letters, from) in &spellings {
                for (index, (at, letter)) in places.iter().enumerate().skip(*from) {
                    if tried == MOST_VARIANTS {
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

fn read(path: &Path) -> Result<Vec<u8>, DictionaryError> {
    let mut bytes = Vec::new();
    let file = File::open(path)?;
    file.take(LARGEST_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LARGEST_FILE {
        return Err(DictionaryError::TooLarge);
    }
    Ok(bytes)
}

/// The encoding both files are in, which the first says in a line such as `SET ISO8859-9`.
/// Without one it is Latin-1, as Hunspell has it.
fn encoding(affixes: &[u8]) -> Result<&'static Encoding, DictionaryError> {
    let bytes = affixes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(affixes);
    let name = bytes.split(|byte| *byte == b'\n').find_map(|line| {
        let rest = line.strip_prefix(b"SET")?;
        rest.first()?
            .is_ascii_whitespace()
            .then(|| rest.trim_ascii())
    });
    let Some(name) = name else {
        return Ok(encoding_rs::WINDOWS_1252);
    };
    let name = name.to_ascii_lowercase();
    let label: &[u8] = match name.as_slice() {
        b"tis620-2533" => b"tis-620",
        name => name.strip_prefix(b"microsoft-").unwrap_or(name),
    };
    Encoding::for_label(label).ok_or(DictionaryError::Encoding)
}

/// The text of a file. A byte that is no character spoils only its own word.
fn decode(bytes: Vec<u8>, encoding: &'static Encoding) -> String {
    let text = if encoding == UTF_8 {
        String::from_utf8(bytes)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
    } else {
        encoding.decode_without_bom_handling(&bytes).0.into_owned()
    };
    match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    }
}

/// The letters the language is written in, in lower case.
fn letters_of(affixes: &str, words: &str) -> HashSet<char> {
    let mut letters = HashSet::new();
    let mut add = |text: &str| {
        for c in text.chars().filter(|c| c.is_alphabetic()) {
            if !letters.contains(&c) {
                letters.insert(c);
                letters.extend(c.to_lowercase().next());
            }
        }
    };
    for line in words.lines().skip(1) {
        add(line.split(['/', '\t']).next().unwrap_or_default());
    }
    for line in affixes.lines() {
        let mut parts = line.split_ascii_whitespace();
        if matches!(parts.next(), Some("SFX" | "PFX"))
            && let Some(added) = parts.nth(2)
            && parts.next().is_some()
        {
            add(added.split('/').next().unwrap_or_default());
        }
    }
    letters
}

/// The files with another number for flag 0, where flags are numbers. The Turkish dictionary has
/// a flag 0, which Hunspell takes and `spellbook` refuses.
fn without_flag_zero<'a>(affixes: &'a str, words: &'a str) -> (Cow<'a, str>, Cow<'a, str>) {
    let numbers = affixes.lines().any(|line| {
        let mut parts = line.split_ascii_whitespace();
        parts.next() == Some("FLAG") && parts.next() == Some("num")
    });
    if !numbers {
        return (affixes.into(), words.into());
    }
    let used: HashSet<&str> = affixes
        .lines()
        .filter(|line| line.starts_with("SFX") || line.starts_with("PFX"))
        .filter_map(|line| line.split_ascii_whitespace().nth(1))
        .collect();
    if !used.contains("0") {
        return (affixes.into(), words.into());
    }
    let Some(free) = (1..=65_000_u32)
        .rev()
        .map(|number| number.to_string())
        .find(|number| !used.contains(number.as_str()))
    else {
        return (affixes.into(), words.into());
    };

    let mut rules = String::with_capacity(affixes.len() + 64);
    for line in affixes.split_inclusive('\n') {
        let mut parts = line.split_ascii_whitespace();
        if matches!(parts.next(), Some("SFX" | "PFX")) {
            for (index, part) in line.split_ascii_whitespace().enumerate() {
                if index > 0 {
                    rules.push(' ');
                }
                match index {
                    1 if part == "0" => rules.push_str(&free),
                    // What is added, with flags of its own: `lar/0,12`.
                    3 => renumber(part, &free, &mut rules),
                    _ => rules.push_str(part),
                }
            }
            rules.push('\n');
        } else {
            rules.push_str(line);
        }
    }
    let mut list = String::with_capacity(words.len() + 1024);
    for line in words.split_inclusive('\n') {
        renumber(line, &free, &mut list);
    }
    (rules.into(), list.into())
}

/// Adds `entry` to `out`, with `free` for a flag 0 behind its slash.
fn renumber(entry: &str, free: &str, out: &mut String) {
    let slash = entry
        .match_indices('/')
        .map(|(at, _)| at)
        .find(|at| !entry[..*at].ends_with('\\'));
    let Some(slash) = slash else {
        out.push_str(entry);
        return;
    };
    let flags = &entry[slash + 1..];
    let end = flags
        .find(|c: char| c.is_ascii_whitespace())
        .unwrap_or(flags.len());
    out.push_str(&entry[..=slash]);
    for (index, flag) in flags[..end].split(',').enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(if flag == "0" { free } else { flag });
    }
    out.push_str(&flags[end..]);
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

    use proptest::prelude::*;

    use super::*;

    /// A small Turkish dictionary, with a flag 0 and suffixes as the real one has them.
    pub(crate) fn turkish() -> Dictionary {
        let affixes = include_str!("../tests/dictionaries/tr_TR.aff");
        let words = include_str!("../tests/dictionaries/tr_TR.dic");
        Dictionary::parse("tr_TR", affixes, words).unwrap()
    }

    /// A small English one.
    pub(crate) fn english() -> Dictionary {
        let affixes = include_str!("../tests/dictionaries/en_US.aff");
        let words = include_str!("../tests/dictionaries/en_US.dic");
        Dictionary::parse("en_US", affixes, words).unwrap()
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

    fn files(affixes: &[u8], words: &[u8]) -> (tempfile::TempDir, Found) {
        let folder = tempfile::tempdir().unwrap();
        let found = Found {
            name: "xx_XX".into(),
            aliases: Vec::new(),
            affixes: folder.path().join("xx_XX.aff"),
            words: folder.path().join("xx_XX.dic"),
        };
        fs::write(&found.affixes, affixes).unwrap();
        fs::write(&found.words, words).unwrap();
        (folder, found)
    }

    #[test]
    fn older_encodings_are_read() {
        for (set, word, expected) in [
            (&b"SET ISO8859-9\n"[..], &b"1\ndo\xf0ru\n"[..], "doğru"),
            (b"SET ISO8859-1\r\n", b"1\r\nStra\xdfe\r\n", "Straße"),
            (b"TRY abc\n", b"1\ncaf\xe9\n", "café"),
            (b"SET microsoft-cp1251\n", b"1\n\xe4\xe0\n", "да"),
            (b"SET KOI8-R\n", b"1\n\xc4\xc1\n", "да"),
            (
                b"\xef\xbb\xbfSET UTF-8\n",
                b"\xef\xbb\xbf1\ncaf\xc3\xa9\n",
                "café",
            ),
            // One bad byte spoils one word.
            (b"SET UTF-8\n", b"2\nbad\xff\nword\n", "word"),
        ] {
            let (_folder, found) = files(set, word);
            let dictionary = Dictionary::read(&found).unwrap();
            assert!(dictionary.knows(expected), "{expected}");
            assert_eq!(dictionary.name(), "xx_XX");
        }
    }

    #[test]
    fn a_broken_dictionary_is_an_error() {
        let read = |affixes: &[u8], words: &[u8]| {
            let (_folder, found) = files(affixes, words);
            Dictionary::read(&found).unwrap_err()
        };
        let damaged = |error| matches!(error, DictionaryError::Damaged(_));
        assert!(matches!(
            read(b"SET x-nothing\n", b"1\nword\n"),
            DictionaryError::Encoding
        ));
        assert!(damaged(read(b"SET UTF-8\n", b"")));
        assert!(damaged(read(b"SET UTF-8\n", b"0\n")));
        assert!(damaged(read(b"SET UTF-8\n", b"many\nword\n")));
        assert!(damaged(read(
            b"SET UTF-8\nSFX A Y 2\nSFX A 0 s .\n",
            b"1\nword/A\n"
        )));
        assert!(damaged(read(b"SET UTF-8\nFLAG num\n", b"1\nword/99999\n")));
        assert!(damaged(read(
            b"\x7fELF\x02\x01",
            b"\x7fELF\x02\x01\n\x00\x00\n"
        )));

        let (folder, found) = files(b"SET UTF-8\n", b"1\nword\n");
        drop(folder);
        assert!(matches!(
            Dictionary::read(&found),
            Err(DictionaryError::Read(_))
        ));
    }

    #[test]
    fn a_file_that_is_too_large_is_not_read() {
        let (_folder, found) = files(b"SET UTF-8\n", b"1\nword\n");
        let words = File::options().write(true).open(&found.words).unwrap();
        words.set_len(LARGEST_FILE + 1).unwrap();
        assert!(matches!(
            Dictionary::read(&found),
            Err(DictionaryError::TooLarge)
        ));
    }

    #[test]
    fn flag_zero_gets_another_number_everywhere() {
        let affixes = "FLAG num\nSFX 0 N 1\nSFX 0 0 da/0,2 .\nSFX 65000 N 1\nSFX 65000 0 x .\n";
        let words = "3\none/0\ntwo/10,0,20 po:0\nand\\/or/0\n";
        let (rules, list) = without_flag_zero(affixes, words);
        assert_eq!(
            rules,
            "FLAG num\nSFX 64999 N 1\nSFX 64999 0 da/64999,2 .\nSFX 65000 N 1\nSFX 65000 0 x .\n"
        );
        assert_eq!(list, "3\none/64999\ntwo/10,64999,20 po:0\nand\\/or/64999\n");
        // Letters for flags, or no flag 0: nothing to do.
        for affixes in [
            "SFX 0 N 1\nSFX 0 0 s .\n",
            "FLAG num\nSFX 1 N 1\nSFX 1 0 s .\n",
        ] {
            assert!(matches!(
                without_flag_zero(affixes, words),
                (Cow::Borrowed(_), Cow::Borrowed(_))
            ));
        }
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

        #[test]
        fn any_files_are_a_dictionary_or_an_error(
            affixes in "(SET UTF-8\n|FLAG (num|long)\n|(SFX|PFX) [0-9A] [YN0] [0-9a-z]( [a-z.]{1,3})?\n|\\PC{0,10}\n){0,6}",
            words in "[0-9]{0,2}\n([a-z]{0,4}(/[0-9A,]{0,5})?\n){0,5}",
        ) {
            if let Ok(dictionary) = Dictionary::parse("tr_TR", &affixes, &words) {
                let _ = dictionary.knows("word");
            }
        }
    }
}
