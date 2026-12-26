//! Characters that change how text looks or reads without showing themselves.
//!
//! Unicode marks such characters `Default_Ignorable_Code_Point`: a renderer draws nothing for
//! them. Some still change what is drawn around them: the bidirectional formatting characters
//! reorder text, so `moc.elpmaxe@` can be made to read as `example.com`, and the zero-width
//! characters make two different texts look alike. Untrusted text that names someone (an address,
//! an account, a sender) or says what a message is (a subject, a preview, a folder's name) must
//! not carry them. This module is the one place that knows which they are; the address parser
//! refuses them, sign-in reuses the same test, and [`clean_line`] removes them from every text a
//! server sends that is shown on one line.

/// Whether `character` is one of Unicode's bidirectional formatting characters: the marks
/// (U+061C, U+200E, U+200F), embeddings and overrides (U+202A to U+202E) and isolates (U+2066 to
/// U+2069). Each can make text read as something it is not.
#[must_use]
pub const fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Whether `character` has Unicode's `Default_Ignorable_Code_Point` property (Unicode 16,
/// `DerivedCoreProperties.txt`): characters that are invisible when shown, such as the soft
/// hyphen, the zero-width space and joiners, the word joiner, the byte order mark, variation
/// selectors, the Hangul fillers, tag characters, and every [bidirectional
/// control](is_bidi_control).
#[must_use]
pub const fn is_default_ignorable(character: char) -> bool {
    matches!(
        character,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// Whether nothing is seen where `character` stands, though it takes room: white space, and the Braille pattern without dots, which
/// Unicode counts among the signs.
pub(crate) const fn is_blank(character: char) -> bool {
    character.is_whitespace() || character == '\u{2800}'
}

/// Makes untrusted `text` safe to show on one line, at most `max_chars` characters long.
///
/// Invisible characters ([`is_default_ignorable`]) are removed; control characters and every kind
/// of whitespace (line and paragraph separators, tabs, no-break spaces, [`is_blank`]) become one space, runs of
/// them collapse to one, and none is left at either end; the result is cut at a character boundary
/// so it holds at most `max_chars` characters. Cleaning a cleaned text changes nothing.
pub(crate) fn clean_line(text: &str, max_chars: usize) -> String {
    let mut cleaned = String::with_capacity(text.len().min(max_chars.saturating_mul(4)));
    let mut count = 0;
    let mut pending_space = false;
    for character in text.chars() {
        if is_default_ignorable(character) {
            continue;
        }
        if is_blank(character) || character.is_control() {
            pending_space = !cleaned.is_empty();
            continue;
        }
        let needed = 1 + usize::from(pending_space);
        if count + needed > max_chars {
            break;
        }
        if pending_space {
            cleaned.push(' ');
            pending_space = false;
        }
        cleaned.push(character);
        count += needed;
    }
    cleaned
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn every_bidi_control_is_named() {
        let all: Vec<char> = ('\0'..=char::MAX).filter(|c| is_bidi_control(*c)).collect();
        assert_eq!(
            all,
            [
                '\u{061C}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}',
                '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'
            ]
        );
    }

    #[test]
    fn the_table_has_the_reviewed_characters_and_their_neighbours_are_visible() {
        for ignorable in [
            '\u{00AD}',
            '\u{034F}',
            '\u{115F}',
            '\u{1160}',
            '\u{17B4}',
            '\u{17B5}',
            '\u{180B}',
            '\u{180E}',
            '\u{180F}',
            '\u{200B}',
            '\u{200C}',
            '\u{200D}',
            '\u{2060}',
            '\u{2064}',
            '\u{206F}',
            '\u{3164}',
            '\u{FE00}',
            '\u{FE0F}',
            '\u{FEFF}',
            '\u{FFA0}',
            '\u{FFF0}',
            '\u{FFF8}',
            '\u{1BCA0}',
            '\u{1BCA3}',
            '\u{1D173}',
            '\u{1D17A}',
            '\u{E0000}',
            '\u{E0001}',
            '\u{E007F}',
            '\u{E0100}',
            '\u{E01EF}',
            '\u{E0FFF}',
        ] {
            assert!(
                is_default_ignorable(ignorable),
                "U+{:04X}",
                u32::from(ignorable)
            );
        }
        for visible in [
            'a',
            ' ',
            '-',
            '\u{00AC}',
            '\u{00AE}',
            '\u{034E}',
            '\u{0350}',
            '\u{061B}',
            '\u{1161}',
            '\u{17B3}',
            '\u{17B6}',
            '\u{180A}',
            '\u{1810}',
            '\u{200A}',
            '\u{2010}',
            '\u{2029}',
            '\u{202F}',
            '\u{205F}',
            '\u{2070}',
            '\u{3163}',
            '\u{3165}',
            '\u{FDFF}',
            '\u{FE10}',
            '\u{FEFE}',
            '\u{FF9F}',
            '\u{FFA1}',
            '\u{FFF9}',
            '\u{FFFD}',
            '\u{1BC9F}',
            '\u{1BCA4}',
            '\u{1D172}',
            '\u{1D17B}',
            '\u{DFFFF}',
            '\u{E1000}',
            '名',
        ] {
            assert!(
                !is_default_ignorable(visible),
                "U+{:04X}",
                u32::from(visible)
            );
        }
    }

    #[test]
    fn lines_are_cleaned_and_cut() {
        assert_eq!(clean_line("  a \n\t b\u{2028}c  ", 10), "a b c");
        assert_eq!(clean_line("a\u{202E}b\u{200B}c", 10), "abc");
        assert_eq!(clean_line("\u{0}\u{7F}x\u{85}y", 10), "x y");
        assert_eq!(clean_line("x\u{2800}\u{2800}y\u{2800}", 10), "x y");
        assert_eq!(clean_line("abcdef", 3), "abc");
        // A space that would be the last character goes with what follows it.
        assert_eq!(clean_line("ab cd", 3), "ab");
        assert_eq!(clean_line("ééé", 2), "éé");
        assert_eq!(clean_line("anything", 0), "");
        assert_eq!(clean_line("", 5), "");
    }

    proptest! {
        #[test]
        fn a_clean_line_is_one_trimmed_line(text in any::<String>(), max in 0_usize..64) {
            let cleaned = clean_line(&text, max);
            prop_assert!(cleaned.chars().count() <= max);
            prop_assert!(!cleaned.chars().any(|c| c.is_control() || is_default_ignorable(c)));
            prop_assert!(!cleaned.chars().any(|c| c.is_whitespace() && c != ' '));
            prop_assert!(!cleaned.contains("  "));
            prop_assert_eq!(cleaned.trim(), cleaned.as_str());
            prop_assert_eq!(clean_line(&cleaned, max), cleaned.clone());
        }

        #[test]
        fn every_bidi_control_is_default_ignorable(character in any::<char>()) {
            if is_bidi_control(character) {
                prop_assert!(is_default_ignorable(character));
            }
        }
    }
}
