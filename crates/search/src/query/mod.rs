//! What is typed into the search box, read.
//!
//! [`Query::parse`] accepts any text, because every text is what someone typed on the way to a
//! query. Words, `"phrases"` and filters (`from:ann`, `before:"last week"`) stand next to each other
//! and all have to be true; `-` or `NOT` in front of one excludes it. What is not a filter is a
//! word: `http://example.com`, `Re:`, a lone `-`.
//!
//! The rules, where they are not obvious:
//! - A word also finds the words that begin with it (`budget`: "budgets"), a phrase in quotes only
//!   itself. A quote that is not closed yet is a phrase still being typed.
//! - `""` inside quotes is a quote. Typographic quotes work as quotes.
//! - A date may be several words without quotes: `after:last week`.
//! - A space after a filter's colon is forgiven: `from: ann`.
//! - A filter without a value that makes sense is an [`Unfinished`] item. It limits nothing, so the
//!   results do not disappear while `is:unr` is being typed, and it says whether typing on can still
//!   help, so the interface can mark `is:banana`.
//!
//! Each [`Item`] knows where it stands in the text, for showing filters as chips; [`Query::complete`]
//! says what can be offered at the cursor. A query keeps its text as typed ([`Query::text`]), and
//! [`Item`]s are written back as something that reads the same.

mod complete;
mod filter;

use std::fmt;
use std::ops::Range;

pub use complete::{Completion, CompletionKind};
pub use filter::{Filter, FilterKey, State, Text};
use filter::{Form, could_become_value};

use crate::dates::{DateOrder, MAX_WORDS, When, could_become_date};

/// A query as it was typed and what it says.
#[derive(Clone, PartialEq, Eq)]
pub struct Query {
    text: String,
    items: Vec<Item>,
    /// The last quote is not closed.
    open: bool,
}

/// One word, phrase or filter of a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    range: Range<usize>,
    value_range: Range<usize>,
    excluded: bool,
    term: Term,
}

/// What an item asks for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Term {
    /// A word anywhere in the message.
    Word(Text),
    /// Words in a row, anywhere in the message.
    Phrase(Text),
    /// A filter.
    Filter(Filter),
    /// A filter without a value that makes sense.
    Unfinished(Unfinished),
}

/// A filter whose value is missing, half typed or wrong.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Unfinished {
    key: FilterKey,
    source: String,
    hopeless: bool,
}

impl Unfinished {
    /// The filter that was begun.
    #[must_use]
    pub const fn key(&self) -> FilterKey {
        self.key
    }

    /// Whether typing on can still give it a value: true for `is:unr`, false for `is:banana`.
    #[must_use]
    pub const fn can_be_finished(&self) -> bool {
        !self.hopeless
    }
}

impl fmt::Debug for Unfinished {
    /// Without what was typed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Unfinished")
            .field("key", &self.key)
            .field("hopeless", &self.hopeless)
            .finish_non_exhaustive()
    }
}

impl Item {
    /// Where it stands in the query's text, in bytes, with what excludes it.
    #[must_use]
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    /// Where its value stands: a filter's without its name, with its quotes; otherwise the item
    /// without what excludes it.
    #[must_use]
    pub fn value_range(&self) -> Range<usize> {
        self.value_range.clone()
    }

    /// Whether messages it is true for are left out.
    #[must_use]
    pub const fn is_excluded(&self) -> bool {
        self.excluded
    }

    /// What it asks for.
    #[must_use]
    pub const fn term(&self) -> &Term {
        &self.term
    }
}

impl fmt::Display for Item {
    /// As it can be typed: read again, it is the same.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.excluded {
            f.write_str("-")?;
        }
        match &self.term {
            Term::Word(text) | Term::Phrase(text) => text.fmt(f),
            Term::Filter(filter) => filter.fmt(f),
            Term::Unfinished(unfinished) => f.write_str(&unfinished.source),
        }
    }
}

impl Query {
    /// Reads a query, with `5/6/2026` as 5 June.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        Self::parse_with(text, DateOrder::DayFirst)
    }

    /// Reads a query.
    #[must_use]
    pub fn parse_with(text: &str, order: DateOrder) -> Self {
        let mut parser = Parser {
            text,
            at: 0,
            order,
            open: false,
        };
        let mut items = Vec::new();
        while let Some(item) = parser.item() {
            items.push(item);
        }
        Self {
            text: text.to_owned(),
            items,
            open: parser.open,
        }
    }

    /// The text as it was typed.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What it says, in order.
    #[must_use]
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// The text without the item at `index`: a chip that was closed. The rest stays as typed.
    #[must_use]
    pub fn without(&self, index: usize) -> String {
        let Some(item) = self.items.get(index) else {
            return self.text.clone();
        };
        let before = self.text[..item.range.start].trim_end();
        let after = self.text[item.range.end..].trim_start();
        let gap = if before.is_empty() || after.is_empty() {
            ""
        } else {
            " "
        };
        format!("{before}{gap}{after}")
    }

    /// The text with a filter added at the end: one that was chosen instead of typed.
    #[must_use]
    pub fn with(&self, filter: &Filter) -> String {
        let mut text = self.text.trim_end().to_owned();
        if self.open {
            // The filter must not become a part of the phrase that is being typed.
            text.push('"');
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&filter.to_string());
        text
    }
}

impl fmt::Display for Query {
    /// The text as it was typed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl fmt::Debug for Query {
    /// Without the text: what someone searches for is private.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Query")
            .field("bytes", &self.text.len())
            .field("items", &self.items)
            .field("open", &self.open)
            .finish()
    }
}

/// The quotes that close what `open` opened; `None` when it is not an opening quote. German opens
/// with the low quote and closes with what English opens with.
fn closing_quotes(open: char) -> Option<&'static [char]> {
    match open {
        '"' => Some(&['"']),
        '“' | '”' => Some(&['”', '"']),
        '„' | '‟' => Some(&['“', '”', '"']),
        _ => None,
    }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    order: DateOrder,
    open: bool,
}

/// The first word of `text`, up to white space.
fn first_word(text: &str) -> &str {
    text.split(char::is_whitespace).next().unwrap_or("")
}

/// The filter `text` begins with, and how long its name is with the colon.
fn filter_name(text: &str) -> Option<(FilterKey, usize)> {
    let colon = text
        .bytes()
        .position(|byte| !byte.is_ascii_alphabetic() && byte != b'_')
        .filter(|&end| text.as_bytes()[end] == b':')?;
    Some((FilterKey::named(&text[..colon])?, colon + 1))
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn skip_space(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }

    fn item(&mut self) -> Option<Item> {
        self.skip_space();
        let start = self.at;
        let rest = self.rest();
        if rest.is_empty() {
            return None;
        }
        let excluded = if let Some(after) = rest.strip_prefix('-') {
            let excludes = after.chars().next().is_some_and(|c| !c.is_whitespace());
            self.at += usize::from(excludes);
            excludes
        } else if first_word(rest) == "NOT" {
            let next = rest[3..].trim_start();
            // Another exclusion after it: then this one is a word.
            let excludes = !next.is_empty() && !next.starts_with('-') && first_word(next) != "NOT";
            if excludes {
                self.at = self.text.len() - next.len();
            }
            excludes
        } else {
            false
        };
        let (value_range, term) = self.term();
        Some(Item {
            range: start..self.at,
            value_range,
            excluded,
            term,
        })
    }

    /// Reads the term at the current place, where there is one, and where its value stands.
    fn term(&mut self) -> (Range<usize>, Term) {
        let start = self.at;
        if let Some(text) = self.quoted() {
            return (start..self.at, Term::Phrase(text));
        }
        if let Some((key, name_len)) = filter_name(self.rest()) {
            self.at += name_len;
            return self.value(key, start);
        }
        let word = first_word(self.rest());
        self.at += word.len();
        (start..self.at, Term::Word(Text::new(word, Form::Bare)))
    }

    /// Reads quoted text, if there is some here.
    fn quoted(&mut self) -> Option<Text> {
        let rest = self.rest();
        let open = rest.chars().next()?;
        let closing = closing_quotes(open)?;
        let mut value = String::new();
        let mut chars = rest.char_indices().skip(1).peekable();
        while let Some((offset, c)) = chars.next() {
            if closing.contains(&c) {
                if c == '"' && chars.peek().is_some_and(|&(_, next)| next == '"') {
                    chars.next();
                } else {
                    self.at += offset + c.len_utf8();
                    return Some(Text::new(value, Form::Quoted));
                }
            }
            value.push(c);
        }
        self.at = self.text.len();
        self.open = true;
        Some(Text::new(value, Form::Open))
    }

    /// Reads the value of the filter whose name began at `start` and ended here.
    fn value(&mut self, key: FilterKey, start: usize) -> (Range<usize>, Term) {
        let colon_end = self.at;
        let spaced = self.rest().starts_with(char::is_whitespace);
        if spaced {
            self.skip_space();
            let rest = self.rest();
            let is_value =
                !rest.starts_with('-') && first_word(rest) != "NOT" && filter_name(rest).is_none();
            if !is_value {
                self.at = colon_end;
                return (colon_end..colon_end, self.unfinished(key, "", start));
            }
        }
        let value_start = self.at;
        let value = if let Some(text) = self.quoted() {
            text
        } else if key.takes_date() {
            self.date_words()
        } else {
            let word = first_word(self.rest());
            self.at += word.len();
            Text::new(word, Form::Bare)
        };
        if let Some(filter) = Filter::read(key, value.clone(), self.order) {
            return (value_start..self.at, Term::Filter(filter));
        }
        if spaced {
            // The word after the space was not meant for the filter.
            self.at = colon_end;
            return (colon_end..colon_end, self.unfinished(key, "", start));
        }
        let term = self.unfinished(key, value.as_str(), start);
        (value_start..self.at, term)
    }

    fn unfinished(&self, key: FilterKey, value: &str, start: usize) -> Term {
        Term::Unfinished(Unfinished {
            key,
            source: self.text[start..self.at].to_owned(),
            hopeless: !could_become_value(key, value),
        })
    }

    /// Takes the words that make a date, as many as belong to it; otherwise what may still become one
    /// at the end of the text; otherwise one word.
    fn date_words(&mut self) -> Text {
        let rest = self.rest();
        let mut ends = Vec::with_capacity(MAX_WORDS);
        let mut end = 0;
        while ends.len() < MAX_WORDS {
            let word_start = end + (rest[end..].len() - rest[end..].trim_start().len());
            let word = first_word(&rest[word_start..]);
            if word.is_empty() {
                break;
            }
            end = word_start + word.len();
            ends.push(end);
        }
        let date = ends
            .iter()
            .rev()
            .find(|&&end| When::parse(&rest[..end], self.order).is_some());
        let end = match date {
            Some(&end) => end,
            None if ends
                .last()
                .is_some_and(|&end| rest[end..].trim().is_empty())
                && could_become_date(rest) =>
            {
                end
            }
            None => ends.first().copied().unwrap_or(0),
        };
        self.at += end;
        Text::new(&rest[..end], Form::Bare)
    }
}

#[cfg(test)]
mod tests;
