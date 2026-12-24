//! Keywords as the names of categories, and back.
//!
//! A keyword is a word of ASCII without some signs, and the user's category has any name. The spelling is the one of folder
//! names (modified UTF-7), with `_` for a space, which is close to what Thunderbird makes of its tags. Five keywords without a
//! name of their own are Thunderbird's first tags, which most other programs know too.
//!
//! What programs mark for themselves (`$Forwarded`, `NonJunk`, …) is no category and has no name.

use base64::Engine as _;

use crate::mutf7::ENGINE;
use crate::response::Keyword;

/// Thunderbird's first tags.
const LABELS: [(&str, &str); 5] = [
    ("$label1", "Important"),
    ("$label2", "Work"),
    ("$label3", "Personal"),
    ("$label4", "To Do"),
    ("$label5", "Later"),
];

/// Marks of programs that do not begin with `$`.
const PROGRAMS: [&str; 9] = [
    "Junk",
    "NonJunk",
    "NotJunk",
    "JunkRecorded",
    "Forwarded",
    "Redirected",
    "Old",
    "Recent",
    "receipt-handled",
];

fn is_of_a_program(word: &str) -> bool {
    word.starts_with('$')
        || PROGRAMS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(word))
}

impl Keyword {
    /// The keyword for a category of this name; `None` when it would be too long.
    #[must_use]
    pub fn of_name(name: &str) -> Option<Self> {
        if let Some((label, _)) = LABELS
            .iter()
            .find(|(_, known)| known.to_lowercase() == name.to_lowercase())
        {
            return Self::new(label);
        }
        let word = spell(name, false);
        // The user's own "Junk" must not turn into the mark of a program.
        let word = if is_of_a_program(&word) {
            spell(name, true)
        } else {
            word
        };
        Self::new(&word)
    }

    /// The name of the category this keyword stands for; `None` for the mark of a program.
    #[must_use]
    pub fn name(&self) -> Option<String> {
        let word = self.as_str();
        if let Some((_, name)) = LABELS
            .iter()
            .find(|(label, _)| label.eq_ignore_ascii_case(word))
        {
            return Some((*name).to_owned());
        }
        if is_of_a_program(word) {
            return None;
        }
        Some(read(word).unwrap_or_else(|| word.to_owned()))
    }
}

/// `whole_first`: the first letter is written in code even if it could stand as it is.
fn spell(name: &str, whole_first: bool) -> String {
    let mut out = String::new();
    let mut units: Vec<u8> = Vec::new();
    let flush = |units: &mut Vec<u8>, out: &mut String| {
        if !units.is_empty() {
            out.push('&');
            out.push_str(&ENGINE.encode(&*units));
            out.push('-');
            units.clear();
        }
    };
    for (index, letter) in name.chars().enumerate() {
        let stands = !(index == 0 && whole_first)
            && letter.is_ascii_graphic()
            && !matches!(letter, '(' | ')' | '{' | '%' | '*' | '"' | '\\' | ']' | '_');
        if stands || letter == ' ' {
            flush(&mut units, &mut out);
            match letter {
                ' ' => out.push('_'),
                '&' => out.push_str("&-"),
                letter => out.push(letter),
            }
        } else {
            let mut buffer = [0; 2];
            for unit in letter.encode_utf16(&mut buffer) {
                units.extend_from_slice(&unit.to_be_bytes());
            }
        }
    }
    flush(&mut units, &mut out);
    out
}

/// `None` when the word is not in this spelling.
fn read(word: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = word;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at].replace('_', " "));
        let (coded, after) = rest[at + 1..].split_once('-')?;
        rest = after;
        if coded.is_empty() {
            out.push('&');
            continue;
        }
        let bytes = ENGINE.decode(coded).ok()?;
        if bytes.len() % 2 != 0 {
            return None;
        }
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes(*pair));
        for letter in char::decode_utf16(units) {
            out.push(letter.ok()?);
        }
    }
    out.push_str(&rest.replace('_', " "));
    Some(out)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn word(name: &str) -> String {
        Keyword::of_name(name).unwrap().as_str().to_owned()
    }

    fn name(word: &str) -> Option<String> {
        Keyword::new(word).unwrap().name()
    }

    #[test]
    fn names_have_a_spelling_others_can_read() {
        assert_eq!(word("Follow up"), "Follow_up");
        assert_eq!(word("Köln"), "K&APY-ln");
        assert_eq!(word("R&D"), "R&-D");
        assert_eq!(word("to do"), "$label4");
        assert_eq!(name("$Label1").as_deref(), Some("Important"));
        // What is not in the spelling is shown as it is.
        assert_eq!(name("AT&T").as_deref(), Some("AT&T"));
        assert_eq!(name("a&!!-b").as_deref(), Some("a&!!-b"));
    }

    #[test]
    fn marks_of_programs_are_no_categories() {
        for mark in ["$Forwarded", "$MDNSent", "NonJunk", "junk", "Old"] {
            assert_eq!(name(mark), None, "{mark}");
        }
        let own = Keyword::of_name("Junk").unwrap();
        assert!(!own.is(&Keyword::new("Junk").unwrap()));
        assert_eq!(own.name().as_deref(), Some("Junk"));
        assert_eq!(name(&word("$5 deals")).as_deref(), Some("$5 deals"));
    }

    #[test]
    fn a_name_that_is_too_long_has_no_keyword() {
        assert_eq!(Keyword::of_name(&"ö".repeat(200)), None);
    }

    proptest! {
        #[test]
        fn every_name_comes_back(name in "[^\\p{C}]{1,40}") {
            let there = Keyword::of_name(&name).unwrap();
            // Only the letter case of the five first tags is theirs.
            prop_assert_eq!(there.name().unwrap().to_lowercase(), name.to_lowercase());
        }

        #[test]
        fn no_keyword_is_too_much(word in "[!-~]{1,60}") {
            if let Some(keyword) = Keyword::new(&word) {
                let _ = keyword.name();
            }
        }
    }
}
