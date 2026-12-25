//! Where a query matches in a text that is shown: positions, not markup, so the interface draws them
//! the way it draws everything.

use std::ops::Range;

use crate::query::{Filter, Query, Term, Text};
use crate::tokens::{each_token, each_token_within};

/// Words in a row to look for.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Needle {
    tokens: Vec<String>,
    /// The last token also stands for the words that begin with it.
    prefix: bool,
}

impl Needle {
    /// What `text` looks for; `None` when nothing in it can be found (only punctuation).
    pub(crate) fn new(text: &Text) -> Option<Self> {
        Self::from_str(text.as_str(), !text.is_exact())
    }

    pub(crate) fn from_str(text: &str, prefix: bool) -> Option<Self> {
        let mut tokens = Vec::new();
        let mut last_is_single = false;
        each_token(text, |token| {
            tokens.push(token.folded.to_owned());
            last_is_single = token.single;
        });
        (!tokens.is_empty()).then_some(Self {
            tokens,
            prefix: prefix && !last_is_single,
        })
    }

    pub(crate) fn tokens(&self) -> &[String] {
        &self.tokens
    }

    pub(crate) const fn is_prefix(&self) -> bool {
        self.prefix
    }

    /// Whether it matches with the tokens that begin at `at`.
    fn matches(&self, tokens: &[(String, Range<usize>)], at: usize) -> bool {
        let Some(found) = tokens.get(at..at + self.tokens.len()) else {
            return false;
        };
        let last = self.tokens.len() - 1;
        self.tokens
            .iter()
            .zip(found)
            .enumerate()
            .all(|(index, (wanted, (token, _)))| {
                token == wanted
                    || (self.prefix && index == last && token.starts_with(wanted.as_str()))
            })
    }

    /// Whether it is somewhere in `text`.
    pub(crate) fn is_in(&self, text: &str) -> bool {
        let tokens = tokens_of(text, usize::MAX);
        (0..tokens.len()).any(|at| self.matches(&tokens, at))
    }

    /// Whether it is the whole of `text`.
    pub(crate) fn is_all_of(&self, text: &str) -> bool {
        let mut wanted = self.tokens.iter();
        let mut same = true;
        each_token(text, |token| {
            same &= wanted.next().is_some_and(|wanted| wanted == token.folded);
        });
        same && wanted.next().is_none()
    }
}

fn tokens_of(text: &str, work: usize) -> Vec<(String, Range<usize>)> {
    let mut tokens = Vec::new();
    each_token_within(text, work, |token| {
        tokens.push((token.folded.to_owned(), token.range()));
    });
    tokens
}

/// The parts of a message a match can be shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// The subject.
    Subject,
    /// Who it is from.
    From,
    /// Someone on the To line.
    To,
    /// Someone on the Cc line.
    Cc,
    /// The text, or the preview of it.
    Body,
    /// An attachment's name.
    Attachment,
}

/// What a query looks for, for marking it in the messages it found.
#[derive(Clone)]
pub struct Highlighter {
    anywhere: Vec<Needle>,
    fields: Vec<(Field, Needle)>,
}

/// A part of a text around its first match.
#[derive(Clone, PartialEq, Eq)]
pub struct Snippet {
    /// The part, on one line.
    pub text: String,
    /// Where the matches are in [`Snippet::text`], in bytes, in order and apart.
    pub matches: Vec<Range<usize>>,
    /// Something of the text is before it.
    pub cut_start: bool,
    /// Something of the text is after it.
    pub cut_end: bool,
}

impl std::fmt::Debug for Snippet {
    /// Without the text: it is a part of a message.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snippet")
            .field("bytes", &self.text.len())
            .field("matches", &self.matches)
            .finish_non_exhaustive()
    }
}

impl Highlighter {
    /// What `query` looks for. What it excludes, and filters that are not about text, mark nothing.
    #[must_use]
    pub fn new(query: &Query) -> Self {
        let mut found = Self {
            anywhere: Vec::new(),
            fields: Vec::new(),
        };
        for item in query.items().iter().filter(|item| !item.is_excluded()) {
            let (field, text) = match item.term() {
                Term::Word(text) | Term::Phrase(text) => (None, text),
                Term::Filter(Filter::From(text)) => (Some(Field::From), text),
                Term::Filter(Filter::To(text)) => (Some(Field::To), text),
                Term::Filter(Filter::Cc(text)) => (Some(Field::Cc), text),
                Term::Filter(Filter::Subject(text)) => (Some(Field::Subject), text),
                Term::Filter(Filter::Attachment(text)) => (Some(Field::Attachment), text),
                _ => continue,
            };
            let Some(needle) = Needle::new(text) else {
                continue;
            };
            match field {
                Some(field) => found.fields.push((field, needle)),
                None => found.anywhere.push(needle),
            }
        }
        found
    }

    /// What a search looks for that knows only words: each of them, as the beginning of a longer one.
    #[must_use]
    pub fn of_words(text: &str) -> Self {
        let words = text.split_whitespace();
        Self {
            anywhere: words
                .filter_map(|word| Needle::from_str(word, true))
                .collect(),
            fields: Vec::new(),
        }
    }

    /// Whether anything is looked for in this part of a message: without it, its text need not be read.
    #[must_use]
    pub fn looks_in(&self, field: Field) -> bool {
        !self.anywhere.is_empty() || self.fields.iter().any(|(of, _)| *of == field)
    }

    /// Where the query matches in a text of a message, in bytes, in order; matches that touch or
    /// overlap are one.
    #[must_use]
    pub fn matches(&self, field: Field, text: &str) -> Vec<Range<usize>> {
        self.matches_within(field, text, usize::MAX)
    }

    /// [`matches`](Self::matches) in the beginning of `text`, as far as `work` steps go: one for an ASCII
    /// character, three or more for others. For a thread that must not wait on what somebody sent.
    #[must_use]
    pub fn matches_within(&self, field: Field, text: &str, work: usize) -> Vec<Range<usize>> {
        let needles: Vec<&Needle> = self
            .fields
            .iter()
            .filter(|(of, _)| *of == field)
            .map(|(_, needle)| needle)
            .chain(&self.anywhere)
            .collect();
        if needles.is_empty() {
            return Vec::new();
        }
        let tokens = tokens_of(text, work);
        let mut found: Vec<Range<usize>> = Vec::new();
        for at in 0..tokens.len() {
            let longest = needles
                .iter()
                .filter(|needle| needle.matches(&tokens, at))
                .map(|needle| needle.tokens.len())
                .max();
            let Some(length) = longest else {
                continue;
            };
            let range = tokens[at].1.start..tokens[at + length - 1].1.end;
            match found.last_mut() {
                Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                _ => found.push(range),
            }
        }
        found
    }

    /// A part of a long text around its first match, at most `max_chars` characters long, cut
    /// between words where it can be, with white space made single spaces. `None` when nothing in
    /// the text matches: the message was found by something else, and its preview says more.
    #[must_use]
    pub fn snippet(&self, field: Field, text: &str, max_chars: usize) -> Option<Snippet> {
        let matches = self.matches(field, text);
        let first = matches.first()?.clone();
        // A third of the room in front of the match: enough to read into it.
        let lead = max_chars / 3;
        let mut start = text[..first.start]
            .char_indices()
            .rev()
            .take(lead)
            .last()
            .map_or(first.start, |(at, _)| at);
        if start > 0 && !text[..start].ends_with(char::is_whitespace) {
            // Into the next word, as long as that is before the match.
            start = text[start..first.start]
                .find(char::is_whitespace)
                .map_or(start, |offset| start + offset);
        }
        let mut line = Line {
            text: String::new(),
            chars: 0,
            starts: Vec::new(),
        };
        let mut end = text.len();
        for (offset, c) in text[start..].char_indices() {
            if line.chars >= max_chars {
                end = start + offset;
                break;
            }
            line.push(c, start + offset);
        }
        let cut_end = !text[end..].trim().is_empty();
        if cut_end && text[end..].starts_with(|c: char| !c.is_whitespace()) {
            // Back to the end of the last whole word, unless that takes the match away.
            if let Some(space) = line.text.rfind(' ')
                && line.source(space).is_some_and(|at| at >= first.end)
            {
                line.text.truncate(space);
                line.starts.retain(|&(at, _)| at < space);
            }
        }
        let shown = line.text.trim_end().len();
        line.text.truncate(shown);
        let matches = matches
            .iter()
            .filter_map(|found| {
                let start = line.position(found.start);
                let end = line.position(found.end);
                (start < end).then_some(start..end)
            })
            .collect();
        Some(Snippet {
            text: line.text,
            matches,
            cut_start: !text[..start].trim().is_empty(),
            cut_end,
        })
    }
}

/// A text being put on one line, with where each of its characters came from.
struct Line {
    text: String,
    chars: usize,
    /// For each character its place in the line and in the source.
    starts: Vec<(usize, usize)>,
}

impl Line {
    fn push(&mut self, c: char, source: usize) {
        let c = if c.is_whitespace() || c.is_control() {
            if self.text.is_empty() || self.text.ends_with(' ') {
                return;
            }
            ' '
        } else {
            c
        };
        self.starts.push((self.text.len(), source));
        self.text.push(c);
        self.chars += 1;
    }

    /// Where a place in the source is in the line; the end when it is after it.
    fn position(&self, source: usize) -> usize {
        let index = self.starts.partition_point(|&(_, from)| from < source);
        self.starts
            .get(index)
            .map_or(self.text.len(), |&(at, _)| at.min(self.text.len()))
    }

    /// Where the character at a place in the line came from.
    fn source(&self, position: usize) -> Option<usize> {
        self.starts
            .binary_search_by_key(&position, |&(at, _)| at)
            .ok()
            .map(|index| self.starts[index].1)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn highlighter(query: &str) -> Highlighter {
        Highlighter::new(&Query::parse(query))
    }

    fn marked(query: &str, field: Field, text: &str) -> String {
        mark(text, &highlighter(query).matches(field, text))
    }

    fn mark(text: &str, matches: &[Range<usize>]) -> String {
        let mut out = text.to_owned();
        for found in matches.iter().rev() {
            out.insert(found.end, ']');
            out.insert(found.start, '[');
        }
        out
    }

    #[test]
    fn plain_words_are_marked_at_their_beginnings_and_mean_nothing_else() {
        let marks = Highlighter::of_words("  plan from:me  \"rel ");
        let marked = |text| mark(text, &marks.matches(Field::Subject, text));
        assert_eq!(marked("Release planning"), "[Release] [planning]");
        assert_eq!(marked("Airplane"), "Airplane");
        let nothing = Highlighter::of_words("   ");
        assert_eq!(
            nothing.matches(Field::Subject, "Release"),
            [] as [std::ops::Range<usize>; 0]
        );
    }

    #[test]
    fn a_text_is_read_as_far_as_the_work_goes() {
        let found = |text: &str, work| {
            highlighter("budget")
                .matches_within(Field::Body, text, work)
                .len()
        };
        assert_eq!(found("budget x budget", 15), 2);
        assert_eq!(found("budget x budget", 9), 1);
        assert_eq!(found("budget x budget", 0), 0);
        // One such character is some twenty steps.
        assert_eq!(found("\u{fdfa}\u{fdfa} budget", 60), 1);
        assert_eq!(found("\u{fdfa}\u{fdfa} budget", 30), 0);
        assert_eq!(found("\u{e4}\u{e4} budget", 30), 1);
    }

    #[test]
    fn a_query_says_where_it_looks() {
        assert!(highlighter("budget").looks_in(Field::Body));
        assert!(!highlighter("from:nadia is:unread -budget").looks_in(Field::Body));
        assert!(highlighter("from:nadia").looks_in(Field::From));
        assert!(!highlighter("").looks_in(Field::Subject));
    }

    #[test]
    fn matches_are_marked_as_they_are_written() {
        for (query, text, expected) in [
            (
                "budget",
                "The Budgets, budget-2026",
                "The [Budgets], [budget]-2026",
            ),
            ("\"budget\"", "Budgets budget", "Budgets [budget]"),
            ("isparta", "ISPARTA'da ısparta", "[ISPARTA]'da [ısparta]"),
            (
                "strasse",
                "Hauptstraße, Straße 5",
                "Hauptstraße, [Straße] 5",
            ),
            ("会議", "明日の会議室", "明日の[会議]室"),
            ("\"a b\" b", "a b c b", "[a b] c [b]"),
            (
                "ann@example.com",
                "Ann <ann@example.com>",
                "Ann <[ann@example.com]>",
            ),
            ("-budget", "budget", "budget"),
            ("...", "a ... b", "a ... b"),
            ("", "a", "a"),
            ("محمد", "مُحَمَّد هنا", "[مُحَمَّد] هنا"),
        ] {
            assert_eq!(marked(query, Field::Body, text), expected, "{query}");
        }
    }

    #[test]
    fn filters_mark_their_own_field() {
        let query = "from:ann subject:plan to:bo cc:cy attachment:pdf is:read x";
        assert_eq!(marked(query, Field::From, "Ann plan x"), "[Ann] plan [x]");
        assert_eq!(marked(query, Field::Subject, "Ann plan"), "Ann [plan]");
        assert_eq!(marked(query, Field::To, "Ann Bob"), "Ann [Bob]");
        assert_eq!(marked(query, Field::Cc, "Cy Bob"), "[Cy] Bob");
        assert_eq!(marked(query, Field::Attachment, "plan.pdf"), "plan.[pdf]");
        assert_eq!(marked(query, Field::Body, "Ann plan"), "Ann plan");
    }

    #[test]
    fn snippets_show_the_first_match_in_its_surroundings() {
        let text =
            "One two three four five six seven\n\n eight  nine budget ten eleven twelve budget";
        let snippet = highlighter("budget")
            .snippet(Field::Body, text, 30)
            .unwrap();
        assert_eq!(
            mark(&snippet.text, &snippet.matches),
            "nine [budget] ten eleven twelve"
        );
        assert!(snippet.cut_start && snippet.cut_end);

        let snippet = highlighter("budget")
            .snippet(Field::Body, text, 500)
            .unwrap();
        assert_eq!(snippet.matches.len(), 2);
        assert!(!snippet.cut_start && !snippet.cut_end);
        assert_eq!(highlighter("absent").snippet(Field::Body, text, 30), None);
        assert!(!format!("{snippet:?}").contains("budget"));
    }

    #[test]
    fn snippets_of_text_without_spaces_keep_the_match() {
        let text = "あ".repeat(100) + "会議" + &"い".repeat(100);
        let snippet = highlighter("会議").snippet(Field::Body, &text, 12).unwrap();
        assert_eq!(
            mark(&snippet.text, &snippet.matches),
            "ああああ[会議]いいいいいい"
        );
    }

    #[test]
    fn a_match_longer_than_the_snippet_is_cut() {
        let snippet = highlighter("aa")
            .snippet(Field::Body, &"a".repeat(50), 10)
            .unwrap();
        assert_eq!(snippet.text, "a".repeat(10));
        assert_eq!(snippet.matches, std::slice::from_ref(&(0..10)));
        assert!(snippet.cut_end);
    }

    proptest! {
        #[test]
        fn positions_can_always_be_drawn(
            query in "[abİß会 \"-]{0,8}",
            text in "([abiIİßs会議\u{301}\u{ad}\n.] ?){0,60}",
            max in 0_usize..40,
        ) {
            let highlighter = highlighter(&query);
            let check = |text: &str, matches: &[Range<usize>]| {
                let mut at = 0;
                for (index, found) in matches.iter().enumerate() {
                    assert!(found.start < found.end && (index == 0 || found.start > at));
                    assert!(text.get(found.clone()).is_some());
                    at = found.end;
                }
            };
            let matches = highlighter.matches(Field::Body, &text);
            check(&text, &matches);
            let snippet = highlighter.snippet(Field::Body, &text, max);
            prop_assert_eq!(snippet.is_some(), !matches.is_empty());
            if let Some(snippet) = snippet {
                check(&snippet.text, &snippet.matches);
                prop_assert!(snippet.text.chars().count() <= max);
                prop_assert!(max < 3 || !snippet.matches.is_empty());
            }
        }
    }
}
