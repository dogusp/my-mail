//! The languages the user chose for checking spelling.

use std::fmt;

/// The most languages that can be chosen.
const MOST: usize = 4;

/// The longest name of a dictionary, in bytes.
const LONGEST: usize = 24;

/// Which dictionaries check what the user writes, by name (`tr_TR`): up to four, each once, and
/// never none, as the switch is for that.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SpellingLanguages {
    // Kept in place, so that the settings stay a plain value.
    names: [Name; MOST],
}

/// A name, padded with zeros; empty for none.
type Name = [u8; LONGEST];

impl SpellingLanguages {
    /// The first four names of `names` that are names of dictionaries; `None` when there is none.
    #[must_use]
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        let mut kept = [Name::default(); MOST];
        let mut count = 0;
        for name in names {
            let is_name = (1..=LONGEST).contains(&name.len())
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
            let mut padded = Name::default();
            if !is_name || count == MOST {
                continue;
            }
            padded[..name.len()].copy_from_slice(name.as_bytes());
            if !kept.contains(&padded) {
                kept[count] = padded;
                count += 1;
            }
        }
        (count > 0).then_some(Self { names: kept })
    }

    /// Their names, in the order they were chosen in.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names
            .iter()
            .filter_map(|name| {
                let end = name.iter().position(|byte| *byte == 0).unwrap_or(LONGEST);
                std::str::from_utf8(&name[..end]).ok()
            })
            .filter(|name| !name.is_empty())
    }
}

impl fmt::Debug for SpellingLanguages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.names()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(names: &[&str]) -> Vec<String> {
        let languages = SpellingLanguages::new(names.iter().copied());
        languages.map_or_else(Vec::new, |all| all.names().map(str::to_owned).collect())
    }

    #[test]
    fn names_are_kept_in_their_order() {
        assert_eq!(kept(&["tr_TR", "en_US"]), ["tr_TR", "en_US"]);
        let longest = "abcdefghijklmnopqrstuvwx";
        assert_eq!(kept(&[longest]), [longest]);
        let languages = SpellingLanguages::new(["tr_TR", "en_US"]).unwrap();
        assert_eq!(format!("{languages:?}"), r#"["tr_TR", "en_US"]"#);
    }

    #[test]
    fn what_is_no_name_twice_or_too_much_is_left_out() {
        assert_eq!(SpellingLanguages::new([]), None);
        assert_eq!(SpellingLanguages::new(["", "../etc", "tür", "a b"]), None);
        assert_eq!(SpellingLanguages::new(["abcdefghijklmnopqrstuvwxy"]), None);
        assert_eq!(kept(&["tr", "tr", "en"]), ["tr", "en"]);
        assert_eq!(kept(&["a", "b", "c", "d", "e"]), ["a", "b", "c", "d"]);
    }
}
