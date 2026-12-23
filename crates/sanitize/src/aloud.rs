//! The text of a message for a screen reader: what the message shows, in its order, a line for each
//! block. It is collected while the message is written.

use std::fmt;

/// What stands between two pieces of text; of several the greatest counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) enum Gap {
    /// Nothing: one word can be made of several pieces.
    #[default]
    None,
    Space,
    /// Another cell of the same row.
    Cell,
    Line,
}

/// The text so far.
#[derive(Debug, Default)]
pub(crate) struct Aloud {
    text: String,
    gap: Gap,
    /// The number of the next item of each open list; `None` where items have no numbers.
    lists: Vec<Option<i64>>,
    /// Said before the next text: the mark of a list's item.
    mark: Option<String>,
    /// How long it may become, in bytes.
    most: usize,
    /// There was more.
    full: bool,
}

/// The text of a message for a screen reader.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ReadAloud {
    /// What the message shows.
    pub text: String,
    /// Whether that is all of it.
    pub is_whole: bool,
}

impl fmt::Debug for ReadAloud {
    /// Sizes only: the message must not reach a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadAloud")
            .field("text_bytes", &self.text.len())
            .field("is_whole", &self.is_whole)
            .finish()
    }
}

impl Aloud {
    /// No text yet, and never more than `most` bytes of it.
    pub(crate) fn new(most: usize) -> Self {
        Self {
            most,
            ..Self::default()
        }
    }

    pub(crate) fn finish(self) -> ReadAloud {
        ReadAloud {
            text: self.text,
            is_whole: !self.full,
        }
    }

    pub(crate) const fn is_full(&self) -> bool {
        self.full
    }

    /// Something ends or begins.
    pub(crate) fn gap(&mut self, gap: Gap) {
        self.gap = self.gap.max(gap);
    }

    /// Adds text; runs of white space are one space, except for the lines of `pre`.
    pub(crate) fn text(&mut self, text: &str, pre: bool) {
        for c in text.chars() {
            if pre && c == '\n' {
                self.gap(Gap::Line);
            } else if c.is_ascii_whitespace() {
                self.gap(Gap::Space);
            } else {
                self.begin();
                self.full |= self.text.len() + c.len_utf8() > self.most;
                if self.full {
                    return;
                }
                self.text.push(c);
            }
        }
    }

    /// Adds words that stand for themselves: what a picture shows.
    pub(crate) fn words(&mut self, words: &str) {
        self.gap(Gap::Space);
        self.text(words, false);
        self.gap(Gap::Space);
    }

    /// How many lists are open.
    pub(crate) fn depth(&self) -> usize {
        self.lists.len()
    }

    /// Only `depth` lists are open any more.
    pub(crate) fn close_lists(&mut self, depth: usize) {
        self.lists.truncate(depth);
    }

    pub(crate) fn open_list(&mut self, first: Option<i64>) {
        self.lists.push(first);
    }

    /// An item of the innermost list begins.
    pub(crate) fn item(&mut self, number: Option<i64>) {
        self.mark = Some(match self.lists.last_mut() {
            Some(Some(next)) => {
                let this = number.unwrap_or(*next);
                *next = this.saturating_add(1);
                format!("{this}. ")
            }
            _ => "\u{2022} ".to_owned(),
        });
    }

    fn begin(&mut self) {
        if self.gap == Gap::None && self.mark.is_none() {
            return;
        }
        let gap = std::mem::take(&mut self.gap);
        let gap = match gap {
            _ if self.text.is_empty() => "",
            Gap::None => "",
            Gap::Space => " ",
            Gap::Cell => ", ",
            Gap::Line => "\n",
        };
        let mark = self.mark.take().unwrap_or_default();
        self.full |= self.text.len() + gap.len() + mark.len() > self.most;
        if !self.full {
            self.text.push_str(gap);
            self.text.push_str(&mark);
        }
    }
}
