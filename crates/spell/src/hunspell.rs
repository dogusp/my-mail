//! Hunspell's dictionaries: reading the two files of one, and its words.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use encoding_rs::{Encoding, UTF_8};

use crate::dictionary::{DictionaryError, Lexicon};
use crate::find::Place;

/// The largest file that is read. The largest dictionary known, Turkish, has 36 MiB of words.
const LARGEST_FILE: u64 = 96 << 20;

/// The words of one language, from Hunspell's files.
pub(crate) struct Hunspell {
    rules: spellbook::Dictionary,
    letters: HashSet<char>,
}

impl Hunspell {
    /// Reads a dictionary. It takes up to a second, and some hundred megabytes for its time.
    pub(crate) fn read(place: &Place) -> Result<Self, DictionaryError> {
        let affixes = read(&place.affixes)?;
        let encoding = encoding(&affixes)?;
        let affixes = decode(affixes, encoding);
        let words = decode(read(&place.words)?, encoding);
        Self::parse(&affixes, &words)
    }

    /// Makes a dictionary of the text of its two files.
    pub(crate) fn parse(affixes: &str, words: &str) -> Result<Self, DictionaryError> {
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
        Ok(Self { rules, letters })
    }
}

impl Lexicon for Hunspell {
    fn most_variants(&self) -> usize {
        2048
    }

    fn has_letter(&self, letter: char) -> bool {
        self.letters.contains(&letter)
    }

    fn has_word(&self, word: &str) -> bool {
        catch_unwind(AssertUnwindSafe(|| self.rules.check(word))).unwrap_or(true)
    }

    fn suggest(&self, word: &str) -> Vec<String> {
        let mut all = Vec::new();
        // Whatever it found before it gave up is still good.
        let _ = catch_unwind(AssertUnwindSafe(|| self.rules.suggest(word, &mut all)));
        all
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
mod tests {
    use std::fs;

    use proptest::prelude::*;

    use super::*;

    fn files(affixes: &[u8], words: &[u8]) -> (tempfile::TempDir, Place) {
        let folder = tempfile::tempdir().unwrap();
        let found = Place {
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
            let dictionary = Hunspell::read(&found).unwrap();
            assert!(dictionary.has_word(expected), "{expected}");
        }
    }

    #[test]
    fn a_broken_dictionary_is_an_error() {
        let read = |affixes: &[u8], words: &[u8]| {
            let (_folder, found) = files(affixes, words);
            Hunspell::read(&found).err().unwrap()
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
            Hunspell::read(&found),
            Err(DictionaryError::Read(_))
        ));
    }

    #[test]
    fn a_file_that_is_too_large_is_not_read() {
        let (_folder, found) = files(b"SET UTF-8\n", b"1\nword\n");
        let words = File::options().write(true).open(&found.words).unwrap();
        words.set_len(LARGEST_FILE + 1).unwrap();
        assert!(matches!(
            Hunspell::read(&found),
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
        fn any_files_are_a_dictionary_or_an_error(
            affixes in "(SET UTF-8\n|FLAG (num|long)\n|(SFX|PFX) [0-9A] [YN0] [0-9a-z]( [a-z.]{1,3})?\n|\\PC{0,10}\n){0,6}",
            words in "[0-9]{0,2}\n([a-z]{0,4}(/[0-9A,]{0,5})?\n){0,5}",
        ) {
            if let Ok(dictionary) = Hunspell::parse(&affixes, &words) {
                let _ = dictionary.has_word("word");
            }
        }
    }
}
