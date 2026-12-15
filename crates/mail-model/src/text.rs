//! Characters that change how text looks or reads without showing themselves.
//!
//! Unicode marks such characters `Default_Ignorable_Code_Point`: a renderer draws nothing for
//! them. Some still change what is drawn around them: the bidirectional formatting characters
//! reorder text, so `moc.elpmaxe@` can be made to read as `example.com`, and the zero-width
//! characters make two different texts look alike. Untrusted text that names someone (an address,
//! an account) must not carry them. This module is the one place that knows which they are; the
//! address parser refuses them and sign-in reuses the same test.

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

    proptest! {
        #[test]
        fn every_bidi_control_is_default_ignorable(character in any::<char>()) {
            if is_bidi_control(character) {
                prop_assert!(is_default_ignorable(character));
            }
        }
    }
}
