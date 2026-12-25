//! Pieces of a file that belong together, and how long they are. A file can have as many of them as it likes, so nobody goes through them to
//! add one: under test it is counted how often one is looked at.

use super::index::Span;

/// Pieces of a file, up to a size that all of them have together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Spans {
    all: Vec<Span>,
    size: u64,
}

impl Spans {
    /// Adds a piece, unless all of them are longer than `most` with it. Whether it did.
    pub(super) fn push(&mut self, span: Span, most: u64) -> bool {
        let size = self.size.saturating_add(span.length);
        if size > most {
            return false;
        }
        self.size = size;
        self.all.push(span);
        true
    }

    /// All of them, in the order of the file.
    pub(super) fn iter(&self) -> impl Iterator<Item = &Span> {
        self.all.iter().inspect(|_| looked_at())
    }
}

#[cfg(not(test))]
const fn looked_at() {}

#[cfg(test)]
thread_local! {
    static LOOKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn looked_at() {
    LOOKS.set(LOOKS.get() + 1);
}

/// How often a piece was looked at in this thread since this was asked before.
#[cfg(test)]
pub(super) fn looks() -> u64 {
    LOOKS.take()
}
