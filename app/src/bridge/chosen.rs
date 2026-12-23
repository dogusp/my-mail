//! Several messages selected in the list (DESIGN §3.12): picked one by one, as a range, or all of
//! them. Plain Rust, tested without Qt.
//!
//! A row is known by what it is, not by where it stands, so rows that come and go around it, or that
//! are far away and not held, change nothing. "Select all" is every message of the list *without* what
//! is unmarked: the same marks, read the other way around.

use std::collections::HashMap;

use my_mail_core::{ListId, MessageId, RowKey, Selection};

use super::list_rows::{Row, Rows, Signal};
use super::messages_view::{Item, RowId};

/// A marked row, or a single message under a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    top: RowId,
    /// The message that names the row, or the one that is marked.
    message: MessageId,
    /// It is a single message under `top`.
    child: bool,
}

/// Where a range starts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Anchor {
    top: RowId,
    child: Option<RowId>,
    /// The row it is in, to read on from when it is not held any more.
    key: RowKey,
    message: MessageId,
    /// Where it stands now, held or not.
    place: usize,
}

/// A range that goes over rows that are not held: they are read from its start to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Walk {
    /// The row to read on from.
    pub(crate) from: RowKey,
    /// Down the list, or up.
    pub(crate) down: bool,
    to: RowId,
}

/// What several messages are selected.
#[derive(Debug, Clone, Default)]
pub(crate) struct Chosen {
    /// The boxes and the bar show.
    selecting: bool,
    /// Everything is selected but what is marked.
    inverse: bool,
    marks: Vec<Mark>,
    anchor: Option<Anchor>,
    walk: Option<Walk>,
}

impl Chosen {
    pub(crate) fn selecting(&self) -> bool {
        self.selecting
    }

    /// Everything the list holds is selected.
    pub(crate) fn everything(&self) -> bool {
        self.inverse && self.marks.is_empty()
    }

    /// The range that is being read.
    pub(crate) fn walk(&self) -> Option<&Walk> {
        self.walk.as_ref()
    }

    fn marked(&self, top: &RowId, child: Option<MessageId>) -> bool {
        self.marks.iter().any(|mark| {
            mark.top == *top && (!mark.child || child.is_some_and(|id| id == mark.message))
        })
    }

    /// Whether the row at `index` is selected.
    pub(crate) fn has(&self, rows: &Rows<Item>, index: usize) -> bool {
        if !self.selecting {
            return false;
        }
        let Some(item) = rows.get(index) else {
            return self.inverse;
        };
        let child = item.child().then(|| item.message().id);
        top_at(rows, index).is_some_and(|top| self.marked(top.id(), child) != self.inverse)
    }

    /// Shows the boxes, with nothing selected, or puts them away.
    pub(crate) fn set_selecting(&mut self, on: bool) {
        *self = Self {
            selecting: on,
            ..Self::default()
        };
    }

    /// The user went to this row alone: ranges start here.
    pub(crate) fn went_to(&mut self, rows: &Rows<Item>, index: usize) {
        *self = Self {
            anchor: anchor(rows, index),
            ..Self::default()
        };
    }

    /// Selects everything.
    pub(crate) fn all(&mut self) {
        self.selecting = true;
        self.inverse = true;
        self.marks.clear();
        self.walk = None;
    }

    /// Selects the row at `index`, or takes it out. The first one takes the current row along, as a
    /// `Ctrl` click does in every list. With the last one gone the boxes go too, unless they were
    /// there before anything was selected.
    pub(crate) fn toggle(&mut self, rows: &Rows<Item>, index: usize, current: Option<usize>) {
        let Some(item) = rows.get(index) else {
            return;
        };
        if !self.selecting {
            self.selecting = true;
            if let Some(current) = current.filter(|current| *current != index) {
                self.mark(rows, current);
            } else if current == Some(index) {
                // It was the one selected: it stays.
                self.mark(rows, index);
                self.anchor = anchor(rows, index);
                return;
            }
        }
        self.walk = None;
        self.anchor = anchor(rows, index);
        let Some((top, at)) = top_at(rows, index).zip(top_place(rows, index)) else {
            return;
        };
        let top = top.id().clone();
        let message = item.message().id;
        let own = |mark: &Mark| {
            mark.top == top
                && mark.child == item.child()
                && (!mark.child || mark.message == message)
        };
        if self.marks.iter().any(own) {
            self.marks.retain(|mark| !own(mark));
        } else if item.child() && self.marked(&top, None) {
            // One message less than the whole conversation: the others stay.
            self.marks.retain(|mark| mark.top != top);
            let others = rows.children(at).iter().map(|child| child.message().id);
            self.marks
                .extend(others.filter(|id| *id != message).map(|message| Mark {
                    top: top.clone(),
                    message,
                    child: true,
                }));
        } else {
            self.mark(rows, index);
        }
    }

    /// Marks a row that is held.
    fn mark(&mut self, rows: &Rows<Item>, index: usize) {
        let (Some(item), Some(top)) = (rows.get(index), top_at(rows, index)) else {
            return;
        };
        let message = item.message().id;
        if self.marked(top.id(), item.child().then_some(message)) {
            return;
        }
        if !item.child() {
            self.marks.retain(|mark| mark.top != *top.id());
        }
        self.marks.push(Mark {
            top: top.id().clone(),
            message,
            child: item.child(),
        });
    }

    /// Selects everything from where the range starts to the row at `index`, and nothing else.
    pub(crate) fn extend(&mut self, rows: &Rows<Item>, index: usize, current: Option<usize>) {
        let Some(end) = top_at(rows, index) else {
            return;
        };
        if self.anchor.is_none() {
            self.anchor = anchor(rows, current.unwrap_or(index));
        }
        let Some(start) = self.anchor.clone() else {
            return;
        };
        self.selecting = true;
        self.inverse = false;
        self.marks.clear();
        self.walk = None;
        let place = rows.find(&start.top).map(|at| {
            let child = start.child.as_ref().and_then(|child| {
                let mut children = rows.children(at).iter();
                children.position(|row| row.id() == child)
            });
            rows.before() + at + child.map_or(0, |child| child + 1)
        });
        if let Some(place) = place {
            for row in place.min(index)..=place.max(index) {
                self.mark(rows, row);
            }
            return;
        }
        // The start was let go: what is between is read from there on.
        self.marks.push(Mark {
            message: start.message,
            top: start.top,
            child: false,
        });
        self.walk = Some(Walk {
            from: start.key,
            down: start.place < index,
            to: end.id().clone(),
        });
    }

    /// Rows of the range came; `more`: there are others after them. The row to read on from, when
    /// its end is not among them.
    pub(crate) fn walked<'a>(
        &mut self,
        items: impl Iterator<Item = &'a Item>,
        more: bool,
    ) -> Option<Walk> {
        let walk = self.walk.take()?;
        let mut last = None;
        for item in items {
            let id = item.id();
            if !self.marked(id, None) {
                self.marks.push(Mark {
                    top: id.clone(),
                    message: item.message().id,
                    child: false,
                });
            }
            if *id == walk.to {
                return None;
            }
            last = Some(item.key().clone());
        }
        // Without an end (it was moved meanwhile) the range ends where the list does.
        self.walk = last.filter(|_| more).map(|from| Walk { from, ..walk });
        self.walk.clone()
    }

    /// The range could not be read: what was read of it stays selected.
    pub(crate) fn walk_failed(&mut self) {
        self.walk = None;
    }

    /// Rows came or went: where a range starts moves along.
    pub(crate) fn moved(&mut self, signal: Signal) {
        if let Some(anchor) = &mut self.anchor {
            anchor.place = signal.follow(anchor.place).unwrap_or_else(|place| place);
        }
    }

    /// These rows are called something else now.
    pub(crate) fn rename(&mut self, names: &HashMap<RowId, RowId>) {
        for mark in &mut self.marks {
            if let Some(name) = names.get(&mark.top) {
                mark.top = name.clone();
            }
        }
        let walked = self.walk.as_mut().map(|walk| &mut walk.to);
        let ranged = self.anchor.as_mut().map(|anchor| &mut anchor.top);
        for top in walked.into_iter().chain(ranged) {
            if let Some(name) = names.get(top) {
                *top = name.clone();
            }
        }
    }

    /// The rows changed: the marks follow what they name, and those of messages that went go.
    pub(crate) fn follow(&mut self, rows: &Rows<Item>, removed: &[MessageId]) {
        if self.marks.is_empty() {
            return;
        }
        self.marks.retain_mut(|mark| {
            let Some(at) = rows.find(&mark.top) else {
                return !removed.contains(&mark.message);
            };
            if !mark.child {
                // A conversation is named by its newest message.
                mark.message = rows.held()[at].message().id;
                return true;
            }
            let children = rows.children(at);
            children.is_empty() || children.iter().any(|row| row.message().id == mark.message)
        });
        // Nothing is left of what was picked: it was moved or deleted.
        if self.marks.is_empty() && !self.inverse {
            self.selecting = false;
        }
    }

    /// What the core acts on; `None` while nothing is selected or a range is still being read.
    pub(crate) fn selection(&self, list: ListId) -> Option<Selection> {
        if !self.selecting || self.walk.is_some() || (self.marks.is_empty() && !self.inverse) {
            return None;
        }
        let named = |child: bool| {
            let marks = self.marks.iter().filter(move |mark| mark.child == child);
            marks.map(|mark| mark.message).collect()
        };
        let (rows, messages, up_to) = (named(false), named(true), None);
        Some(if self.inverse {
            Selection::AllBut {
                list,
                rows,
                messages,
                up_to,
            }
        } else {
            Selection::Rows {
                list,
                rows,
                messages,
                up_to,
            }
        })
    }

    /// The places of the held rows that are selected.
    pub(crate) fn held<'a>(&'a self, rows: &'a Rows<Item>) -> impl Iterator<Item = &'a Item> {
        (rows.before()..rows.before() + rows.held().len())
            .filter(|index| self.has(rows, *index))
            .filter_map(|index| {
                let item = rows.get(index)?;
                // Under a conversation that is selected whole, its messages are counted already.
                let whole = item.child()
                    && top_at(rows, index)
                        .is_some_and(|top| self.marked(top.id(), None) != self.inverse);
                (!whole).then_some(item)
            })
    }
}

/// The place among the held rows of the conversation the row is in, or of the row itself.
fn top_place(rows: &Rows<Item>, index: usize) -> Option<usize> {
    let at = index.checked_sub(rows.before())?;
    let held = rows.held().get(..=at)?;
    held.iter().rposition(|row| !row.child())
}

fn top_at(rows: &Rows<Item>, index: usize) -> Option<&Item> {
    top_place(rows, index).map(|at| &*rows.held()[at])
}

fn anchor(rows: &Rows<Item>, index: usize) -> Option<Anchor> {
    let item = rows.get(index)?;
    let top = top_at(rows, index)?;
    Some(Anchor {
        message: top.message().id,
        place: index,
        top: top.id().clone(),
        child: item.child().then(|| item.id().clone()),
        key: top.key().clone(),
    })
}
