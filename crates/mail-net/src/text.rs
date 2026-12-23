//! What a server says in its own words.

use std::fmt;

use my_mail_model::{is_bidi_control, is_default_ignorable};

/// The most characters kept of one text.
const MAX_CHARS: usize = 300;

/// A server's own words, cleaned to one line of at most 300 characters without control or
/// invisible characters.
///
/// They may quote an address or a subject, so `Debug` shows only how long they are and there is
/// no `Display`: whoever shows them to the user asks for them by name.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ServerText(String);

impl ServerText {
    /// Cleans what a server sent. Bytes that are not UTF-8 become replacement characters.
    #[must_use]
    pub fn new(raw: &[u8]) -> Self {
        // Four bytes a character at most; the rest is never looked at.
        let raw = &raw[..raw.len().min(MAX_CHARS * 8)];
        let mut text = String::new();
        let mut space = false;
        let mut count = 0;
        for c in String::from_utf8_lossy(raw).chars() {
            if c.is_whitespace() {
                space = count > 0;
                continue;
            }
            if c.is_control() || is_bidi_control(c) || is_default_ignorable(c) {
                continue;
            }
            if count + usize::from(space) >= MAX_CHARS {
                break;
            }
            if space {
                text.push(' ');
                count += 1;
                space = false;
            }
            text.push(c);
            count += 1;
        }
        Self(text)
    }

    /// The words, for the "Details" the user opens. Never for a log.
    #[must_use]
    pub fn for_user(&self) -> &str {
        &self.0
    }

    /// Whether the server said nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for ServerText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{} characters]", self.0.chars().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_cleaned_and_hidden_from_debug() {
        let text = ServerText::new(b"  Mailbox\tof\r\n ann@example.org \xe2\x80\xae is\x07 full ");
        assert_eq!(text.for_user(), "Mailbox of ann@example.org is full");
        assert_eq!(format!("{text:?}"), "[34 characters]");
        assert!(ServerText::new(b" \0 ").is_empty());
    }

    #[test]
    fn long_and_broken_words_are_bounded() {
        let long = ServerText::new(&vec![b'a'; 1_000_000]);
        assert_eq!(long.for_user().len(), MAX_CHARS);
        let words = ServerText::new(&b"ab ".repeat(1_000));
        assert!(words.for_user().chars().count() <= MAX_CHARS);
        assert!(!words.for_user().ends_with(' '));
        assert_eq!(ServerText::new(b"a\xffb").for_user(), "a\u{fffd}b");
    }
}
