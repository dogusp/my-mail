//! Where the words that are searched for stand in a text that is shown.

use std::ops::Range;

use my_mail_search::{DateOrder, Field, Highlighter, Query};

/// How much of a text is searched for marks, in the steps of [`Highlighter::matches_within`]: a million
/// ASCII characters, or half a million Cyrillic ones. It is done on the interface's thread.
const MAX_WORK: usize = 2_000_000;

/// The most places that are marked: nobody looks at more, and the page draws each of them.
const MAX_MARKS: usize = 10_000;

/// The words of a search, to be marked in an open message.
#[derive(Clone)]
pub struct SearchMarks {
    marks: Highlighter,
}

impl std::fmt::Debug for SearchMarks {
    /// Without the words.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SearchMarks")
    }
}

impl SearchMarks {
    /// Of a search as it was typed.
    #[must_use]
    pub fn new(text: &str, date_order: DateOrder) -> Self {
        let query = Query::parse_with(text, date_order);
        Self {
            marks: Highlighter::new(&query),
        }
    }

    /// The marks of a part of a message, as the interface takes them ([`utf16_marks`]); empty when
    /// nothing in it matches.
    #[must_use]
    pub fn of(&self, field: Field, text: &str) -> String {
        let mut places = self.marks.matches_within(field, text, MAX_WORK);
        places.truncate(MAX_MARKS);
        utf16_marks(text, &places)
    }
}

/// Ranges of a text as `start+length` pairs with spaces between them, in UTF-16 units: how Qt counts
/// (`docs/ARCHITECTURE.md` §9.6). The ranges are in bytes, in order and apart, as [`Highlighter`] and
/// its snippets have them; one that does not fit the text is left out.
#[must_use]
pub fn utf16_marks(text: &str, ranges: &[Range<usize>]) -> String {
    let units = |part: &str| part.encode_utf16().count();
    let mut marks = Vec::with_capacity(ranges.len());
    let (mut byte, mut unit) = (0, 0);
    for range in ranges {
        let (Some(before), Some(inside)) = (text.get(byte..range.start), text.get(range.clone()))
        else {
            continue;
        };
        let start = unit + units(before);
        let length = units(inside);
        marks.push(format!("{start}+{length}"));
        (byte, unit) = (range.end, start + length);
    }
    marks.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// And cover the whole word that begins with what was typed.
    #[test]
    fn marks_count_as_qt_does() {
        let marks = SearchMarks::new("budget from:nadia", DateOrder::DayFirst);
        assert_eq!(marks.of(Field::Subject, "Budget"), "0+6");
        assert_eq!(
            marks.of(Field::Body, "🎉 é budget, and a budgets"),
            "5+6 19+7"
        );
        assert_eq!(marks.of(Field::Subject, "Nadia"), "");
        assert_eq!(marks.of(Field::From, "Nadia"), "0+5");
        assert_eq!(marks.of(Field::Subject, ""), "");
        assert_eq!(
            SearchMarks::new("", DateOrder::DayFirst).of(Field::Body, "budget"),
            ""
        );
    }

    /// A message can be a million characters that are eighteen each, or as many words that match.
    #[test]
    fn a_long_text_is_marked_as_far_as_its_beginning() {
        let marks = SearchMarks::new("budget a", DateOrder::DayFirst);
        let of = |text: String| marks.of(Field::Body, &text);
        assert_eq!(of("\u{fdfa}".repeat(1_000_000) + " budget"), "");
        assert_eq!(of("x".repeat(999_000) + " budget"), "999001+6");
        assert_eq!(of("\u{434}".repeat(500_000) + " budget"), "500001+6");
        assert_eq!(of("a ".repeat(500_000)).split(' ').count(), MAX_MARKS);
    }

    #[test]
    fn the_words_are_not_logged() {
        let marks = SearchMarks::new("budget", DateOrder::DayFirst);
        assert_eq!(format!("{marks:?}"), "SearchMarks");
    }

    #[test]
    fn a_range_that_does_not_fit_is_left_out() {
        // The middle of é, beyond the end, and one behind the last.
        let ranges = [1..2, 0..2, 0..1, 3..9, 2..3];
        assert_eq!(utf16_marks("éab", &ranges), "0+1 1+1");
    }
}
