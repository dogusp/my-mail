//! What can be offered while a query is typed.

use std::ops::Range;

use super::filter::{HAS, IS};
use super::{FilterKey, Item, Query, Term};
use crate::dates::PHRASES;

/// What is being typed at the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    /// A word that may become the name of a filter.
    Name,
    /// The value of a filter.
    Value(FilterKey),
}

/// What can be offered at the cursor.
#[derive(Clone, PartialEq, Eq)]
pub struct Completion {
    /// What is being typed.
    pub kind: CompletionKind,
    /// The part of the text a choice replaces.
    pub range: Range<usize>,
    /// What was typed of it before the cursor, without quotes: for a person, a folder, an account or
    /// a category the caller looks up its own names with it, and writes the chosen one as
    /// [`Text::exact`](super::Text::exact) does.
    pub typed: String,
    /// The choices this crate knows, as they are typed: names of filters with their colon, the
    /// values of `is:` and `has:`, dates.
    pub choices: Vec<String>,
}

impl std::fmt::Debug for Completion {
    /// Without what was typed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Completion")
            .field("kind", &self.kind)
            .field("range", &self.range)
            .field("choices", &self.choices)
            .finish_non_exhaustive()
    }
}

impl Query {
    /// What can be offered with the cursor at `cursor` (in bytes); `None` where nothing is being
    /// typed, in a phrase, and in a word no filter begins with.
    #[must_use]
    pub fn complete(&self, cursor: usize) -> Option<Completion> {
        if !self.text.is_char_boundary(cursor) {
            return None;
        }
        let item = self.item_at(cursor)?;
        let key = match &item.term {
            Term::Phrase(_) => return None,
            Term::Word(_) => return self.complete_name(item, cursor),
            Term::Filter(filter) => filter.key(),
            Term::Unfinished(unfinished) => unfinished.key(),
        };
        if cursor < item.value_range.start {
            return self.complete_name(item, cursor);
        }
        // With the cursor after the space of `from: `, the value begins at the cursor.
        let range = if cursor > item.value_range.end {
            cursor..cursor
        } else {
            item.value_range()
        };
        let typed = self.text[range.start..cursor]
            .trim_start_matches(['"', '“', '”', '„', '‟'])
            .replace("\"\"", "\"");
        let start = typed.to_lowercase();
        let choices = match key {
            FilterKey::Is => begin_with(IS[..3].iter().map(|(name, _)| *name), &start),
            FilterKey::Has => begin_with(HAS[..1].iter().map(|(name, _)| *name), &start),
            FilterKey::Before | FilterKey::After | FilterKey::On => {
                begin_with(PHRASES.into_iter(), &start)
            }
            _ => Vec::new(),
        };
        Some(Completion {
            kind: CompletionKind::Value(key),
            range,
            typed,
            choices,
        })
    }

    /// The item the cursor is in or directly behind. A filter that waits for its value also owns
    /// the white space at the end of the text.
    fn item_at(&self, cursor: usize) -> Option<&Item> {
        let item = self
            .items
            .iter()
            .rev()
            .find(|item| item.range.start < cursor)?;
        let waits = matches!(item.term, Term::Unfinished(_)) && item.value_range.is_empty();
        let near =
            cursor <= item.range.end || (waits && self.text[item.range.end..].trim().is_empty());
        near.then_some(item)
    }

    /// Offers the filters whose name begins with what stands before the cursor.
    fn complete_name(&self, item: &Item, cursor: usize) -> Option<Completion> {
        let (start, end) = if matches!(item.term, Term::Word(_)) {
            (item.value_range.start, item.value_range.end)
        } else {
            // The name with its colon, after what excludes it.
            let end = self.text[..item.value_range.start].rfind(':')? + 1;
            let start = self.text[..end - 1]
                .rfind(|c: char| !c.is_ascii_alphabetic() && c != '_')
                .map_or(0, |before| before + 1);
            (start, end)
        };
        let typed = self.text.get(start..cursor)?;
        let names = FilterKey::ALL.into_iter().map(FilterKey::name);
        let mut choices = begin_with(names, &typed.to_lowercase());
        if typed.is_empty() || choices.is_empty() {
            return None;
        }
        for choice in &mut choices {
            choice.push(':');
        }
        Some(Completion {
            kind: CompletionKind::Name,
            range: start..end,
            typed: typed.to_owned(),
            choices,
        })
    }
}

/// The known words that begin with `start`, in quotes where they need them.
fn begin_with<'a>(known: impl Iterator<Item = &'a str>, start: &str) -> Vec<String> {
    known
        .filter(|word| word.starts_with(start))
        .map(|word| {
            if word.contains(' ') {
                format!("\"{word}\"")
            } else {
                word.to_owned()
            }
        })
        .collect()
}
