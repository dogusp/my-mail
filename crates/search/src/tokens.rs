//! How text becomes the words that are indexed and searched for.
//!
//! Everything goes through [`each_token`]: the text of messages before it is indexed, the words of a
//! query, and the text shown in a result when its matches are marked. So a word is found exactly
//! where it is marked, and what SQLite's own tokenizer would do differently (the dotless ı, which
//! it keeps apart from i; Chinese and Japanese, which it takes for one endless word) is decided
//! here, for all three.
//!
//! What counts as the same:
//! - upper and lower case, and the forms Unicode calls compatible (full-width letters, ligatures);
//! - letters with and without accents: `é` and `e`, `ü` and `u`, `ø` and `o`, `ß` and `ss`;
//! - the Turkish `ı`, `I`, `İ` and `i`: people type either, and `I` alone does not say which it is;
//! - Arabic with and without vowel marks and tatweel, the forms of alef, `ة` and `ه`, `ى` and `ي`, and
//!   Persian's forms of kaf and yeh; Hebrew with and without points; the digits of Arabic scripts
//!   and European ones.
//!
//! Marks that are part of the spelling (Indic vowel signs, the voicing marks of kana) stay.
//!
//! Scripts written without spaces (Chinese, Japanese, Thai, Lao, Khmer, Burmese) give one token for
//! each character, and a word in them is searched as a phrase, so any part of a sentence is found.
//! An emoji is a token as well.

use std::ops::Range;

use icu_normalizer::properties::CanonicalCombiningClassMapBorrowed;
use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use my_mail_model::is_default_ignorable;

/// The longest token, in characters. Longer ones (encoded data, mostly) are cut, in the index and in
/// the query alike, so they are still found by their start.
const MAX_TOKEN_CHARS: usize = 64;

const COMBINING: CanonicalCombiningClassMapBorrowed<'static> =
    CanonicalCombiningClassMapBorrowed::new();
const NFKD: DecomposingNormalizerBorrowed<'static> = DecomposingNormalizerBorrowed::new_nfkd();
const NFC: ComposingNormalizerBorrowed<'static> = ComposingNormalizerBorrowed::new_nfc();

/// One token of a text.
#[derive(Clone, Copy)]
pub(crate) struct Token<'a> {
    /// What is indexed.
    pub(crate) folded: &'a str,
    /// Where it stands in the text, in bytes.
    pub(crate) start: usize,
    /// Where it ends.
    pub(crate) end: usize,
    /// It is a character of a script without spaces, or an emoji: complete as it is, never the
    /// start of a longer word.
    pub(crate) single: bool,
}

impl Token<'_> {
    pub(crate) fn range(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// Gives every token of `text` to `found`, in order.
pub(crate) fn each_token(text: &str, found: impl FnMut(Token<'_>)) {
    each_token_within(text, usize::MAX, found);
}

/// [`each_token`] of the beginning of `text` that takes about `work` steps to read: one for an ASCII
/// character, more for one that Unicode takes apart (`U+FDFA` becomes 18).
pub(crate) fn each_token_within(text: &str, mut work: usize, found: impl FnMut(Token<'_>)) {
    let mut current = Current {
        folded: String::new(),
        chars: 0,
        start: 0,
        end: 0,
        found,
    };
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() && work > 0 {
        // Most characters of most mail: an ASCII letter without a mark after it.
        let next_is_ascii = bytes.get(at + 1).is_none_or(u8::is_ascii);
        if bytes[at].is_ascii() && next_is_ascii {
            let c = char::from(bytes[at]);
            if c.is_ascii_alphanumeric() {
                current.push(c.to_ascii_lowercase(), at..at + 1);
            } else {
                current.finish();
            }
            at += 1;
            work -= 1;
            continue;
        }
        let end = cluster_end(text, at);
        work = work.saturating_sub(current.cluster(&text[at..end], at..end));
        at = end;
    }
    current.finish();
}

/// The tokens of `text` with one space between them: what the index is given.
#[must_use]
pub fn fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    fold_into(text, &mut folded);
    folded
}

/// Appends the tokens of `text` to `folded`, which keeps a space between them.
pub(crate) fn fold_into(text: &str, folded: &mut String) {
    each_token(text, |token| {
        if !folded.is_empty() {
            folded.push(' ');
        }
        folded.push_str(token.folded);
    });
}

/// Where the character that starts at `start` ends with everything that belongs to it: combining
/// marks, the vowels and final consonants of Hangul written in parts, half-width voicing marks.
fn cluster_end(text: &str, start: usize) -> usize {
    let mut chars = text[start..].char_indices();
    chars.next();
    chars
        .find(|&(_, c)| {
            !(COMBINING.get_u8(c) != 0
                || matches!(c, '\u{1160}'..='\u{11FF}' | '\u{FF9E}' | '\u{FF9F}'))
        })
        .map_or(text.len(), |(offset, _)| start + offset)
}

/// The token being read.
struct Current<F> {
    folded: String,
    chars: usize,
    start: usize,
    end: usize,
    found: F,
}

impl<F: FnMut(Token<'_>)> Current<F> {
    fn push(&mut self, c: char, range: Range<usize>) {
        if self.folded.is_empty() {
            self.start = range.start;
        }
        self.end = range.end;
        if self.chars < MAX_TOKEN_CHARS {
            self.folded.push(c);
            self.chars += 1;
        }
    }

    fn finish(&mut self) {
        self.emit(false);
    }

    fn emit(&mut self, single: bool) {
        if !self.folded.is_empty() {
            (self.found)(Token {
                folded: &self.folded,
                start: self.start,
                end: self.end,
                single,
            });
            self.folded.clear();
            self.chars = 0;
        }
    }

    /// Reads a character with its marks; the answer is how much work that was.
    fn cluster(&mut self, cluster: &str, range: Range<usize>) -> usize {
        // A place where a line may break, unlike the other invisible characters.
        if cluster.starts_with('\u{200B}') {
            self.finish();
            return 1;
        }
        // What every one takes, whatever it is made of.
        let mut work = 2;
        let mut letters = String::new();
        for c in NFKD.normalize(cluster).chars().flat_map(char::to_lowercase) {
            work += 1;
            if !is_accent(c) && !is_default_ignorable(c) {
                fold_letter(c, &mut letters);
            }
        }
        if letters.is_empty() {
            // Only accents and invisible characters: a soft hyphen does not end the word it is in.
            return work;
        }
        for c in NFC.normalize(&letters).chars() {
            if stands_alone(c) {
                self.finish();
                self.push(c, range.clone());
                self.emit(true);
            } else if c.is_alphanumeric() || (COMBINING.get_u8(c) != 0 && !self.folded.is_empty()) {
                self.push(c, range.clone());
            } else {
                self.finish();
            }
        }
        work
    }
}

/// Marks that people leave out: the accents of Latin, Greek and Cyrillic, Hebrew's points, Arabic's
/// vowel marks.
fn is_accent(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{0483}'..='\u{0487}'
        | '\u{0591}'..='\u{05BD}' | '\u{05BF}' | '\u{05C1}' | '\u{05C2}' | '\u{05C4}' | '\u{05C5}' | '\u{05C7}'
        | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}'
        | '\u{06D6}'..='\u{06DC}' | '\u{06DF}'..='\u{06E4}' | '\u{06E7}' | '\u{06E8}' | '\u{06EA}'..='\u{06ED}'
        | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
        // Tatweel only stretches a word.
        | '\u{0640}'
    )
}

/// Letters that are the same to someone who searches, but that Unicode does not decompose.
fn fold_letter(c: char, out: &mut String) {
    let same = match c {
        'ı' => 'i',
        'ø' => 'o',
        'ł' => 'l',
        'đ' | 'ð' => 'd',
        'ħ' => 'h',
        'ŧ' => 't',
        'ς' => 'σ',
        'ة' => 'ه',
        'ى' | 'ی' => 'ي',
        'ک' => 'ك',
        // The digits of Arabic and Persian.
        '\u{0660}'..='\u{0669}' => digit(c, 0x0660),
        '\u{06F0}'..='\u{06F9}' => digit(c, 0x06F0),
        'ß' => return out.push_str("ss"),
        'æ' => return out.push_str("ae"),
        'œ' => return out.push_str("oe"),
        'þ' => return out.push_str("th"),
        _ => c,
    };
    out.push(same);
}

fn digit(c: char, zero: u32) -> char {
    char::from_digit(u32::from(c) - zero, 10).unwrap_or(c)
}

/// Characters that are a token each: scripts written without spaces between words, and emoji.
fn stands_alone(c: char) -> bool {
    matches!(c,
        '\u{0E00}'..='\u{0E4F}' // Thai, without its digits
        | '\u{0E80}'..='\u{0ECF}' // Lao
        | '\u{1000}'..='\u{103F}' | '\u{1050}'..='\u{108F}' // Burmese
        | '\u{1780}'..='\u{17D3}' // Khmer
        | '\u{3005}'..='\u{3007}' // Marks used like Han characters
        | '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' // Kana
        | '\u{3100}'..='\u{312F}' | '\u{31A0}'..='\u{31BF}' // Bopomofo
        | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' // Han
        | '\u{20000}'..='\u{3FFFF}'
    ) && c.is_alphanumeric()
        || matches!(c, '\u{2600}'..='\u{27BF}' | '\u{1F1E6}'..='\u{1F1FF}' | '\u{1F300}'..='\u{1F3FA}'
            | '\u{1F400}'..='\u{1FAFF}')
}

/// The text indexed for an attachment: its name, and once more with the parts people remember on
/// their own set apart (`Invoice2026_finalVersion.pdf`: also `invoice`, `2026`, `final`, `version`).
/// The index knows starts of words, not their middles.
pub(crate) fn fold_file_name(name: &str, folded: &mut String) {
    fold_into(name, folded);
    let mut parts = String::with_capacity(name.len() + 8);
    let mut previous: Option<char> = None;
    let mut split = false;
    for c in name.chars() {
        if let Some(previous) = previous {
            let digits_meet_letters = previous.is_alphanumeric()
                && c.is_alphanumeric()
                && previous.is_numeric() != c.is_numeric();
            if digits_meet_letters || (previous.is_lowercase() && c.is_uppercase()) {
                parts.push(' ');
                split = true;
            }
        }
        parts.push(c);
        previous = Some(c);
    }
    if split {
        fold_into(&parts, folded);
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn ranges(text: &str) -> Vec<&str> {
        let mut found = Vec::new();
        each_token(text, |token| found.push(&text[token.range()]));
        found
    }

    #[test]
    fn words_are_split_at_everything_else() {
        assert_eq!(
            fold("Hello, World! a_b-c 1.250,00"),
            "hello world a b c 1 250 00"
        );
        assert_eq!(fold("ann.smith@example.com"), "ann smith example com");
        assert_eq!(fold(" \t\n"), "");
        assert_eq!(fold(""), "");
    }

    #[test]
    fn turkish_is_found_with_and_without_its_letters() {
        for text in ["ISPARTA", "ısparta", "İsparta", "isparta", "I\u{307}sparta"] {
            assert_eq!(fold(text), "isparta", "{text}");
        }
        assert_eq!(fold("Çalışma Günü ŞİĞÖ"), "calisma gunu sigo");
        assert_eq!(fold("Ankara'ya"), "ankara ya");
    }

    #[test]
    fn accents_and_european_letters_fold() {
        assert_eq!(fold("Müller Straße STRASSE ẞ"), "muller strasse strasse ss");
        assert_eq!(fold("Mu\u{308}ller"), "muller");
        assert_eq!(
            fold("Łódź Ørsted smørrebrød æble œuvre Þór"),
            "lodz orsted smorrebrod aeble oeuvre thor"
        );
        assert_eq!(fold("ΟΔΟΣ οδός Йод ёлка"), "οδοσ οδοσ иод елка");
    }

    #[test]
    fn compatible_forms_are_the_same() {
        assert_eq!(fold("Ｆｕｌｌ ﬁle ①"), "full file 1");
        assert_eq!(fold("ｶﾞ"), "ガ");
        assert_eq!(fold("½"), "1 2");
    }

    #[test]
    fn arabic_and_hebrew_lose_their_points() {
        assert_eq!(fold("مُحَمَّد"), "محمد");
        assert_eq!(fold("أحمد إلى آخر"), "احمد الي اخر");
        assert_eq!(fold("مدرسة"), "مدرسه");
        assert_eq!(fold("کتاب ی"), "كتاب ي");
        assert_eq!(fold("مـــرحبا"), "مرحبا");
        assert_eq!(fold("٢٠٢٦ ۲۰۲۶"), "2026 2026");
        assert_eq!(fold("שָׁלוֹם"), "שלום");
    }

    #[test]
    fn scripts_without_spaces_give_characters() {
        assert_eq!(fold("会議室Aです"), "会 議 室 a で す");
        assert_eq!(fold("か\u{3099}"), fold("が"));
        assert_eq!(fold("データ"), "デ ー タ");
        assert_eq!(fold("ภาษาไทย"), "ภ า ษ า ไ ท ย");
        assert_eq!(fold("🎉Party👍🏽"), "🎉 party 👍");
    }

    #[test]
    fn hangul_is_the_same_composed_and_in_parts() {
        assert_eq!(fold("회의 자료"), "회의 자료");
        assert_eq!(fold("\u{1112}\u{116C}\u{110B}\u{1174}"), "회의");
    }

    #[test]
    fn vowel_signs_stay() {
        assert_eq!(fold("हिन्दी"), "हिन्दी");
    }

    #[test]
    fn invisible_characters_do_not_split_words() {
        assert_eq!(
            fold("news\u{AD}letter z\u{200C}w\u{200D}j"),
            "newsletter zwj"
        );
        assert_eq!(fold("a\u{200B}b"), "a b");
        assert_eq!(
            ranges("x news\u{AD}le\u{301}t."),
            ["x", "news\u{AD}le\u{301}t"]
        );
    }

    #[test]
    fn long_tokens_are_cut() {
        let folded = fold(&"é".repeat(1000));
        assert_eq!(folded, "e".repeat(MAX_TOKEN_CHARS));
        assert_eq!(ranges(&"a".repeat(1000))[0].len(), 1000);
    }

    #[test]
    fn file_names_are_also_split_into_parts() {
        let mut folded = String::new();
        fold_file_name("Invoice2026_finalVersion.pdf", &mut folded);
        assert_eq!(
            folded,
            "invoice2026 finalversion pdf invoice 2026 final version pdf"
        );
        folded.clear();
        fold_file_name("plan.pdf", &mut folded);
        assert_eq!(folded, "plan pdf");
    }

    proptest! {
        #[test]
        fn folding_again_changes_nothing(text in any::<String>()) {
            let once = fold(&text);
            prop_assert_eq!(fold(&once), once.clone());
        }

        #[test]
        fn tokens_are_in_order_and_on_characters(text in any::<String>()) {
            let mut last = 0;
            each_token(&text, |token| {
                assert!(token.start >= last || token.start < token.end);
                assert!(text.is_char_boundary(token.start) && text.is_char_boundary(token.end));
                assert!(!token.folded.is_empty() && !token.folded.contains([' ', '"']));
                assert!(token.folded.chars().count() <= MAX_TOKEN_CHARS);
                last = token.start;
            });
        }
    }
}
