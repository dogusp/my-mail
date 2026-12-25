//! The ids messages carry themselves (RFC 5322 3.6.4): the `Message-ID`, and the `References` of an answer.
//!
//! Whoever wrote a message chose them, so two messages can have the same one, and an id proves nothing. Where a server gives a
//! message no lasting id, they are what it is found again by, together with something else.

use std::fmt;

/// The longest `Message-ID`, in bytes: a line of a message is no longer.
pub const MAX_INTERNET_ID_LEN: usize = 998;
/// The most ids that are kept of `References`.
pub const MAX_REFERENCES: usize = 50;
/// The longest `References` that are kept, in bytes.
pub const MAX_REFERENCES_LEN: usize = 16_384;

/// The `Message-ID` of a message, without its angle brackets. Its host can name a person's computer, so `Debug` does not
/// show it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InternetId(String);

impl InternetId {
    /// The id in `text`, with or without angle brackets; `None` when there is none, when it is too long, or when it has
    /// spaces, brackets or control characters inside.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let inner = text
            .strip_prefix('<')
            .and_then(|rest| rest.strip_suffix('>'))
            .unwrap_or(text);
        let is_usable = (1..=MAX_INTERNET_ID_LEN).contains(&inner.len())
            && !inner.chars().any(|letter| {
                letter.is_whitespace() || letter.is_control() || "<>".contains(letter)
            });
        is_usable.then(|| Self(inner.to_owned()))
    }

    /// The id without angle brackets.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for InternetId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("InternetId(<redacted>)")
    }
}

/// The ids in a message's `References`, the oldest first: of a long row the first and the last ones, as an answer does it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct References(Vec<InternetId>);

impl References {
    /// The ids in the text of a `References` or `In-Reply-To` header; what is none is left out.
    #[must_use]
    pub fn new(header: &str) -> Self {
        Self::of(header.split('<').skip(1).filter_map(|rest| {
            let (id, _) = rest.split_once('>')?;
            InternetId::new(id)
        }))
    }

    /// These ids, each once, within [`MAX_REFERENCES`] and [`MAX_REFERENCES_LEN`].
    #[must_use]
    pub fn of(ids: impl IntoIterator<Item = InternetId>) -> Self {
        let mut all: Vec<InternetId> = Vec::new();
        for id in ids {
            if !all.contains(&id) {
                all.push(id);
            }
            // The first stays, and of the others the newest.
            if all.len() > MAX_REFERENCES {
                all.remove(1);
            }
        }
        let mut length: usize = all.iter().map(|id| id.0.len() + 3).sum();
        while length > MAX_REFERENCES_LEN && all.len() > 1 {
            length -= all.remove(1).0.len() + 3;
        }
        Self(all)
    }

    /// Each of them.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &InternetId> {
        self.0.iter()
    }

    /// Whether there is none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// As a header has them, and as [`Self::new`] reads them.
    #[must_use]
    pub fn to_line(&self) -> String {
        self.0
            .iter()
            .map(|id| format!("<{}>", id.0))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn an_id_is_the_same_with_and_without_brackets() {
        let id = InternetId::new(" <a.1@example.com>\r\n").unwrap();
        assert_eq!(id.as_str(), "a.1@example.com");
        assert_eq!(InternetId::new("a.1@example.com"), Some(id.clone()));
        assert!(!format!("{id:?}").contains("example"));
        assert!(InternetId::new("grüße@example.com").is_some());
        assert!(InternetId::new(&"a".repeat(MAX_INTERNET_ID_LEN)).is_some());
        for bad in ["", "<>", " ", "<a b>", "<a", "a>", "<a><b>", "a\u{7}b"] {
            assert_eq!(InternetId::new(bad), None, "{bad}");
        }
        assert_eq!(InternetId::new(&"a".repeat(MAX_INTERNET_ID_LEN + 1)), None);
    }

    #[test]
    fn references_are_read_whatever_stands_between_them() {
        let read = References::new("<a@x>\r\n\t<b@x>,<a@x> junk <c d> <c@x> <open");
        assert_eq!(read.to_line(), "<a@x> <b@x> <c@x>");
        assert!(References::new("no ids").is_empty());
        assert_eq!(read.iter().count(), 3);
    }

    #[test]
    fn of_a_long_row_the_ends_stay() {
        let ids = (0..200).filter_map(|number| InternetId::new(&number.to_string()));
        let kept: Vec<String> = References::of(ids)
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect();
        assert_eq!(kept.len(), MAX_REFERENCES);
        assert_eq!((kept[0].as_str(), kept[1].as_str()), ("0", "151"));
        assert_eq!(kept.last().unwrap(), "199");
    }

    proptest! {
        #[test]
        fn what_is_kept_is_short_and_comes_back(ids in proptest::collection::vec("[a-z]{1,900}", 0..80)) {
            let kept = References::of(ids.iter().filter_map(|id| InternetId::new(id)));
            prop_assert!(kept.to_line().len() <= MAX_REFERENCES_LEN);
            prop_assert_eq!(kept.is_empty(), ids.is_empty());
            prop_assert_eq!(References::new(&kept.to_line()), kept);
        }

        #[test]
        fn nothing_a_stranger_writes_breaks_it(text in any::<String>()) {
            let kept = References::new(&text);
            prop_assert!(kept.iter().count() <= MAX_REFERENCES);
            let _ = InternetId::new(&text);
        }
    }
}
