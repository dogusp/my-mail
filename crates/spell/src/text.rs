//! What in a text is a word that can be checked.

use std::borrow::Cow;

use icu_normalizer::ComposingNormalizerBorrowed;

/// Longer than any word of a dictionary, compounds and all: a key, a hash, a line of a table.
const LONGEST: usize = 48;

/// A word that can be checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word<'a> {
    /// Where it starts, in UTF-16 units.
    pub start: usize,
    /// How long it is there, in UTF-16 units.
    pub length: usize,
    /// The word as dictionaries write it: letters composed, a plain apostrophe, nothing invisible.
    pub text: Cow<'a, str>,
}

/// The words of `text` that can be checked.
///
/// Left out are addresses and paths, words with digits or underscores, single letters, and words
/// with a capital inside: abbreviations and product names, as Outlook leaves them out.
/// U+FFFC stands for what is no text here (a picture, a link) and parts words.
pub fn words(text: &str) -> impl Iterator<Item = Word<'_>> {
    let mut offset = 0;
    text.split_inclusive(ends_chunk).flat_map(move |chunk| {
        let start = offset;
        offset += utf16(chunk);
        let body = chunk.trim_end_matches(ends_chunk);
        let found = if is_prose(body) {
            words_of(body, start)
        } else {
            Vec::new()
        };
        found.into_iter()
    })
}

/// The word of `text` that `position` is in or at an edge of.
#[must_use]
pub fn word_at(text: &str, position: usize) -> Option<Word<'_>> {
    words(text).find(|word| (word.start..=word.start + word.length).contains(&position))
}

fn utf16(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

fn ends_chunk(c: char) -> bool {
    c.is_whitespace() || c == '\u{fffc}'
}

/// Whether the characters between two spaces are words, and no address, path or name of a file.
fn is_prose(chunk: &str) -> bool {
    if chunk.contains(['@', '_', '\\']) || chunk.contains("://") {
        return false;
    }
    let bare = chunk.trim_start_matches(|c: char| !c.is_alphanumeric() && !"/~#.".contains(c));
    if bare.starts_with(['/', '#']) || bare.starts_with("~/") {
        return false;
    }
    // `example.com`, `notes.txt`, `e.g.`: a dot, or a colon with its port, between two letters.
    let mut before = ' ';
    let mut chars = chunk.chars().peekable();
    while let Some(c) = chars.next() {
        let after = chars.peek().copied().unwrap_or(' ');
        if (c == '.' || c == ':') && before.is_alphanumeric() && after.is_alphanumeric() {
            return false;
        }
        before = c;
    }
    true
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '\u{2bc}')
}

/// Combining marks, and what is not seen inside a word.
fn is_joined(c: char) -> bool {
    matches!(
        c,
        '\u{300}'..='\u{36f}' | '\u{ad}' | '\u{200c}' | '\u{200d}'
    )
}

fn words_of(chunk: &str, start: usize) -> Vec<Word<'_>> {
    let mut found = Vec::new();
    let mut begin: Option<(usize, usize)> = None;
    let mut at = start;
    let mut chars = chunk.char_indices().peekable();
    while let Some((byte, c)) = chars.next() {
        let inside = c.is_alphanumeric()
            || begin.is_some()
                && (is_joined(c)
                    || is_apostrophe(c)
                        && chars.peek().is_some_and(|(_, next)| next.is_alphanumeric()));
        if inside {
            begin.get_or_insert((byte, at));
        } else if let Some((from, place)) = begin.take() {
            found.extend(word(&chunk[from..byte], place));
        }
        at += c.len_utf16();
    }
    if let Some((from, place)) = begin {
        found.extend(word(&chunk[from..], place));
    }
    found
}

fn word(written: &str, start: usize) -> Option<Word<'_>> {
    let mut letters = 0;
    for c in written.chars() {
        if c.is_numeric() || letters > 0 && c.is_uppercase() {
            return None;
        }
        letters += usize::from(c.is_alphabetic());
    }
    if !(2..=LONGEST).contains(&letters) {
        return None;
    }
    Some(Word {
        start,
        length: utf16(written),
        text: plain(written),
    })
}

/// A word as dictionaries write it.
pub(crate) fn plain(word: &str) -> Cow<'_, str> {
    if word
        .chars()
        .all(|c| c != '\'' && !is_apostrophe(c) && !is_joined(c))
    {
        return Cow::Borrowed(word);
    }
    let visible: String = word
        .chars()
        .filter(|c| !matches!(c, '\u{ad}' | '\u{200c}' | '\u{200d}'))
        .map(|c| if is_apostrophe(c) { '\'' } else { c })
        .collect();
    let composed = ComposingNormalizerBorrowed::new_nfc().normalize(&visible);
    Cow::Owned(composed.into_owned())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn found(text: &str) -> Vec<String> {
        words(text).map(|word| word.text.into_owned()).collect()
    }

    #[test]
    fn words_are_found_with_their_places() {
        let text = "Merhaba, \u{1f600} dünya (well-known)!";
        let units: Vec<u16> = text.encode_utf16().collect();
        let places: Vec<String> = words(text)
            .map(|word| String::from_utf16(&units[word.start..word.start + word.length]).unwrap())
            .collect();
        assert_eq!(places, ["Merhaba", "dünya", "well", "known"]);
        assert_eq!(words(text).nth(1).unwrap().start, 12);
    }

    #[test]
    fn what_is_no_prose_is_left_alone() {
        for text in [
            "alex@example.com",
            "https://example.com/teh",
            "example.com",
            "(www.example.com/teh)",
            "mailto:teh",
            "notes.txt,",
            "/usr/share/teh",
            "~/teh",
            "C:\\teh",
            "#teh",
            "@teh",
            "teh_file",
            "abc123 2026'da 3rd",
            "PDF NATO'nun iPhone PDFs McDonald ABD'nin",
            "a I ı",
            "",
            "123 — … !",
            &"a".repeat(49),
        ] {
            assert_eq!(found(text), [""; 0], "{text}");
        }
        assert_eq!(
            found("and/or, teh.\u{fffc}end"),
            ["and", "or", "teh", "end"]
        );
        assert_eq!(
            found("\"Quoted\" 'single' (teh)"),
            ["Quoted", "single", "teh"]
        );
    }

    #[test]
    fn a_word_is_looked_up_as_dictionaries_write_it() {
        assert_eq!(
            found("İstanbul\u{2019}da don't dogs'"),
            ["İstanbul'da", "don't", "dogs"]
        );
        // A cedilla of its own, and a soft hyphen.
        assert_eq!(found("s\u{327}eker"), ["şeker"]);
        assert_eq!(found("win\u{ad}dow"), ["window"]);
        assert_eq!(words("s\u{327}eker").next().unwrap().length, 6);
    }

    #[test]
    fn the_word_at_a_place_is_the_one_around_it() {
        let text = "one two";
        for (position, expected) in [(0, "one"), (3, "one"), (4, "two"), (7, "two")] {
            assert_eq!(
                word_at(text, position).unwrap().text,
                expected,
                "{position}"
            );
        }
        assert_eq!(word_at(text, 8), None);
        assert_eq!(word_at("a, b", 2), None);
    }

    proptest! {
        #[test]
        fn places_are_in_the_text_and_in_order(text in "[a-zğı '’@./:\u{ad}\u{327}\u{1f600}\u{fffc}A-C0-1-]{0,60}|\\PC{0,40}") {
            let length = text.encode_utf16().count();
            let mut last = 0;
            for word in words(&text) {
                prop_assert!(word.start >= last && word.length >= 2);
                last = word.start + word.length;
                prop_assert!(last <= length);
            }
        }
    }
}
