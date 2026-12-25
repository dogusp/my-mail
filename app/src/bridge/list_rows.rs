//! The rows of a windowed list model, and the edits that change them. Plain Rust, tested without
//! Qt.
//!
//! [`Rows`] has a place for **every** row of the list and holds the data of one stretch of them:
//! `before` rows that are only counted, the held rows, `after` rows that are only counted. A list of
//! 100 000 messages so costs as much as the part near the screen. A held row may have rows of its
//! own under it (the messages of an expanded conversation, [`Row::child`]); a place that is only
//! counted never has.
//!
//! Every change is an [`Edit`]: it says which rows come, go or change ([`Edit::signal`]), and
//! [`Rows::apply`] makes it. The view logic plans on its own copy and records the edits; the model
//! replays them between Qt's begin and end calls, so what Qt is told and what it reads agree at
//! every step.

use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

/// A row a list can hold.
pub(crate) trait Row: PartialEq {
    /// What the row is, whatever it shows and wherever it stands.
    type Id: Clone + Eq + Hash;

    /// Its identity among the rows of its kind (top rows, or the rows under one top row).
    fn id(&self) -> &Self::Id;

    /// Whether it stands under the top row before it.
    fn child(&self) -> bool;
}

/// An end of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    Top,
    Bottom,
}

/// One change of the rows. Positions (`at`) count from the first held row.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Edit<R> {
    /// That many rows more at an end of the list, only counted.
    Grow(End, usize),
    /// That many of the counted rows at an end fewer.
    Shrink(End, usize),
    /// New rows among the held ones.
    Insert { at: usize, rows: Vec<Rc<R>> },
    /// Held rows gone.
    Remove { at: usize, count: usize },
    /// Held rows that show something else.
    Update { at: usize, rows: Vec<Rc<R>> },
    /// The data of the counted rows right before the first held one, or right after the last.
    Load(End, Vec<Rc<R>>),
    /// Held rows at an end that are only counted again. None of them is a child.
    Drop(End, usize),
    /// With nothing held: the data of the rows from `at` (counted from the list's first) on.
    Place { at: usize, rows: Vec<Rc<R>> },
}

impl<R> Clone for Edit<R> {
    fn clone(&self) -> Self {
        match self {
            Self::Grow(end, count) => Self::Grow(*end, *count),
            Self::Shrink(end, count) => Self::Shrink(*end, *count),
            Self::Insert { at, rows } => Self::Insert {
                at: *at,
                rows: rows.clone(),
            },
            Self::Remove { at, count } => Self::Remove {
                at: *at,
                count: *count,
            },
            Self::Update { at, rows } => Self::Update {
                at: *at,
                rows: rows.clone(),
            },
            Self::Load(end, rows) => Self::Load(*end, rows.clone()),
            Self::Drop(end, count) => Self::Drop(*end, *count),
            Self::Place { at, rows } => Self::Place {
                at: *at,
                rows: rows.clone(),
            },
        }
    }
}

/// What an edit is to a model: the rows `first..first + count` come, go or change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Signal {
    Inserted { first: usize, count: usize },
    Removed { first: usize, count: usize },
    Changed { first: usize, count: usize },
}

impl Signal {
    /// Where the row at `index` is afterwards; `Err` says where it was when it is gone.
    pub(crate) fn follow(self, index: usize) -> Result<usize, usize> {
        match self {
            Self::Inserted { first, count } if first <= index => Ok(index + count),
            Self::Removed { first, count } if index >= first + count => Ok(index - count),
            Self::Removed { first, .. } if index >= first => Err(first),
            _ => Ok(index),
        }
    }
}

/// The rows of a list.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Rows<R> {
    before: usize,
    held: Vec<Rc<R>>,
    after: usize,
}

impl<R> Default for Rows<R> {
    fn default() -> Self {
        Self {
            before: 0,
            held: Vec::new(),
            after: 0,
        }
    }
}

impl<R: Row> Rows<R> {
    /// How many rows there are, held or not.
    pub(crate) fn len(&self) -> usize {
        self.before + self.held.len() + self.after
    }

    /// How many rows come before the first held one. They are all top rows.
    pub(crate) fn before(&self) -> usize {
        self.before
    }

    /// The held rows.
    pub(crate) fn held(&self) -> &[Rc<R>] {
        &self.held
    }

    /// How many of the held rows are top rows.
    pub(crate) fn held_tops(&self) -> usize {
        self.held.iter().filter(|row| !row.child()).count()
    }

    /// How many top rows there are.
    pub(crate) fn tops(&self) -> usize {
        self.before + self.held_tops() + self.after
    }

    /// The row at `index`, when it is held.
    pub(crate) fn get(&self, index: usize) -> Option<&R> {
        self.held
            .get(index.checked_sub(self.before)?)
            .map(Rc::as_ref)
    }

    /// Whether the row at `index` has rows under it.
    pub(crate) fn open(&self, index: usize) -> bool {
        self.get(index).is_some_and(|row| !row.child())
            && self.get(index + 1).is_some_and(Row::child)
    }

    /// Which top row the row at `index` is, or is under.
    pub(crate) fn top_of(&self, index: usize) -> usize {
        let Some(at) = index.checked_sub(self.before) else {
            return index;
        };
        let held = at.min(self.held.len());
        let tops = self.held[..held].iter().filter(|row| !row.child()).count();
        if at < self.held.len() {
            self.before + tops - usize::from(self.held[at].child())
        } else {
            self.before + tops + (at - self.held.len())
        }
    }

    /// The rows under the held top row at `at` (counted from the first held row).
    pub(crate) fn children(&self, at: usize) -> &[Rc<R>] {
        let rest = self.held.get(at + 1..).unwrap_or(&[]);
        let count = rest.iter().take_while(|row| row.child()).count();
        &rest[..count]
    }

    /// Where a held top row is, counted from the first held row.
    pub(crate) fn find(&self, id: &R::Id) -> Option<usize> {
        self.held
            .iter()
            .position(|row| !row.child() && row.id() == id)
    }

    /// What `edit` will be to a model that has these rows now.
    pub(crate) fn signal(&self, edit: &Edit<R>) -> Signal {
        let held = self.before;
        let bottom = self.before + self.held.len();
        match edit {
            Edit::Grow(End::Top, count) => Signal::Inserted {
                first: 0,
                count: *count,
            },
            Edit::Grow(End::Bottom, count) => Signal::Inserted {
                first: self.len(),
                count: *count,
            },
            Edit::Shrink(End::Top, count) => Signal::Removed {
                first: 0,
                count: *count,
            },
            Edit::Shrink(End::Bottom, count) => Signal::Removed {
                first: self.len() - count,
                count: *count,
            },
            Edit::Insert { at, rows } => Signal::Inserted {
                first: held + at,
                count: rows.len(),
            },
            Edit::Remove { at, count } => Signal::Removed {
                first: held + at,
                count: *count,
            },
            Edit::Update { at, rows } => Signal::Changed {
                first: held + at,
                count: rows.len(),
            },
            Edit::Load(End::Top, rows) => Signal::Changed {
                first: held - rows.len(),
                count: rows.len(),
            },
            Edit::Load(End::Bottom, rows) => Signal::Changed {
                first: bottom,
                count: rows.len(),
            },
            Edit::Drop(End::Top, count) => Signal::Changed {
                first: held,
                count: *count,
            },
            Edit::Drop(End::Bottom, count) => Signal::Changed {
                first: bottom - count,
                count: *count,
            },
            Edit::Place { at, rows } => Signal::Changed {
                first: *at,
                count: rows.len(),
            },
        }
    }

    /// Makes `edit`.
    pub(crate) fn apply(&mut self, edit: &Edit<R>) {
        match edit {
            Edit::Grow(End::Top, count) => self.before += count,
            Edit::Grow(End::Bottom, count) => self.after += count,
            Edit::Shrink(End::Top, count) => self.before -= count,
            Edit::Shrink(End::Bottom, count) => self.after -= count,
            Edit::Insert { at, rows } => {
                self.held.splice(at..at, rows.iter().cloned());
            }
            Edit::Remove { at, count } => {
                self.held.drain(*at..at + count);
            }
            Edit::Update { at, rows } => {
                self.held.splice(*at..at + rows.len(), rows.iter().cloned());
            }
            Edit::Load(End::Top, rows) => {
                self.before -= rows.len();
                self.held.splice(0..0, rows.iter().cloned());
            }
            Edit::Load(End::Bottom, rows) => {
                self.after -= rows.len();
                self.held.extend(rows.iter().cloned());
            }
            Edit::Drop(End::Top, count) => {
                self.held.drain(..count);
                self.before += count;
            }
            Edit::Drop(End::Bottom, count) => {
                self.held.truncate(self.held.len() - count);
                self.after += count;
            }
            Edit::Place { at, rows } => {
                debug_assert!(self.held.is_empty(), "nothing is held");
                let all = self.before + self.after;
                self.before = *at;
                self.after = all - at - rows.len();
                self.held.clone_from(rows);
            }
        }
        // With nothing held, every counted row comes after.
        if self.held.is_empty() {
            self.after += std::mem::take(&mut self.before);
        }
    }
}

/// Rows, and the edits made to them since they were last taken.
#[derive(Debug)]
pub(crate) struct Planned<R> {
    rows: Rows<R>,
    edits: Vec<Edit<R>>,
    signals: Vec<Signal>,
}

impl<R> Default for Planned<R> {
    fn default() -> Self {
        Self {
            rows: Rows::default(),
            edits: Vec::new(),
            signals: Vec::new(),
        }
    }
}

impl<R: Row> Planned<R> {
    /// The rows as they are after every edit.
    pub(crate) fn rows(&self) -> &Rows<R> {
        &self.rows
    }

    /// The edits made since the last call, for the model to replay.
    pub(crate) fn take(&mut self) -> Vec<Edit<R>> {
        std::mem::take(&mut self.edits)
    }

    /// What the edits since the last call were, for whoever keeps a place in the rows.
    pub(crate) fn take_signals(&mut self) -> Vec<Signal> {
        std::mem::take(&mut self.signals)
    }

    fn edit(&mut self, edit: Edit<R>) {
        let nothing = match &edit {
            Edit::Grow(_, count)
            | Edit::Shrink(_, count)
            | Edit::Drop(_, count)
            | Edit::Remove { count, .. } => *count == 0,
            Edit::Insert { rows, .. }
            | Edit::Update { rows, .. }
            | Edit::Load(_, rows)
            | Edit::Place { rows, .. } => rows.is_empty(),
        };
        if nothing {
            return;
        }
        self.signals.push(self.rows.signal(&edit));
        self.rows.apply(&edit);
        self.edits.push(edit);
    }

    /// Another list: every row goes, and `total` rows come, of which `rows` are the first.
    pub(crate) fn replace(&mut self, rows: Vec<Rc<R>>, total: usize) {
        let held = self.rows.held.len();
        self.edit(Edit::Remove { at: 0, count: held });
        self.edit(Edit::Shrink(End::Bottom, self.rows.len()));
        let rest = total.saturating_sub(rows.len());
        self.edit(Edit::Insert { at: 0, rows });
        self.edit(Edit::Grow(End::Bottom, rest));
    }

    /// The list was read again: `window` are its rows from `start` on, of `total` rows. Rows that
    /// are held and still there keep their place and what is under them; everything else is
    /// inserted, removed or loaded around them.
    ///
    /// When no held row is found again, the rows stay where they are and show what is there now.
    pub(crate) fn refresh(&mut self, start: usize, window: Vec<Rc<R>>, total: usize) {
        let total = total.max(start + window.len());
        let old: Vec<R::Id> = self.tops().map(|(_, row)| row.id().clone()).collect();
        let new: Vec<R::Id> = window.iter().map(|row| row.id().clone()).collect();
        let kept = common(&old, &new);
        let (Some(&(_, first)), Some(&(_, last))) = (kept.first(), kept.last()) else {
            self.unhold();
            self.resize(total);
            self.edit(Edit::Place {
                at: start,
                rows: window,
            });
            return;
        };

        // The rows that are gone, from the end so that the places before them stay right.
        let mut stay = vec![false; old.len()];
        for (from, _) in &kept {
            stay[*from] = true;
        }
        let places: Vec<usize> = self.tops().map(|(at, _)| at).collect();
        let mut end = self.rows.held.len();
        let mut gone = 0;
        for (at, stays) in places.iter().zip(&stay).rev() {
            if *stays {
                self.edit(Edit::Remove {
                    at: end,
                    count: gone,
                });
                gone = 0;
                end = *at;
            } else {
                gone += end - at;
                end = *at;
            }
        }
        self.edit(Edit::Remove {
            at: end,
            count: gone,
        });

        // What comes before the first row that stayed.
        let mut window = window;
        let tail = window.split_off(last + 1);
        let middle = window.split_off(first);
        let wanted = start + first;
        if self.rows.before == 0 {
            self.edit(Edit::Insert {
                at: 0,
                rows: window,
            });
            self.edit(Edit::Grow(End::Top, start));
        } else {
            let before = self.rows.before;
            self.edit(Edit::Grow(End::Top, wanted.saturating_sub(before)));
            self.edit(Edit::Shrink(End::Top, before.saturating_sub(wanted)));
            self.edit(Edit::Load(End::Top, window));
        }

        // Between the first and the last: new rows, and what the others show now.
        let mut at = middle
            .first()
            .and_then(|row| self.rows.find(row.id()))
            .unwrap_or(0);
        let mut coming: Vec<Rc<R>> = Vec::new();
        for row in middle {
            let here = self.rows.held.get(at).filter(|held| held.id() == row.id());
            if let Some(here) = here {
                let changed = **here != *row;
                let count = coming.len();
                self.edit(Edit::Insert {
                    at,
                    rows: std::mem::take(&mut coming),
                });
                at += count;
                if changed {
                    self.edit(Edit::Update {
                        at,
                        rows: vec![row],
                    });
                }
                at += 1 + self.rows.children(at).len();
            } else {
                coming.push(row);
            }
        }
        debug_assert!(
            coming.is_empty(),
            "the last row of the middle is a kept one"
        );

        // What comes after the last.
        let wanted = total - (start + last + 1);
        if self.rows.after == 0 {
            let rest = wanted - tail.len();
            self.edit(Edit::Insert {
                at: self.rows.held.len(),
                rows: tail,
            });
            self.edit(Edit::Grow(End::Bottom, rest));
        } else {
            let after = self.rows.after;
            self.edit(Edit::Grow(End::Bottom, wanted.saturating_sub(after)));
            self.edit(Edit::Shrink(End::Bottom, after.saturating_sub(wanted)));
            self.edit(Edit::Load(End::Bottom, tail));
        }
    }

    /// The held top rows and where they are.
    fn tops(&self) -> impl Iterator<Item = (usize, &Rc<R>)> {
        self.rows
            .held
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.child())
    }

    /// Rows read on from an end of the held ones; `more` says whether the list goes on after them.
    pub(crate) fn extend(&mut self, end: End, rows: Vec<Rc<R>>, more: bool) {
        let counted = match end {
            End::Top => self.rows.before,
            End::Bottom => self.rows.after,
        };
        let wanted = rows.len() + usize::from(more);
        self.edit(Edit::Grow(end, wanted.saturating_sub(counted)));
        if !more {
            self.edit(Edit::Shrink(end, counted.saturating_sub(rows.len())));
        }
        self.edit(Edit::Load(end, rows));
    }

    /// Another stretch of the same list is held: `rows`, the first of which is the list's `at`th.
    pub(crate) fn place(&mut self, at: usize, rows: Vec<Rc<R>>) {
        self.unhold();
        let needed = at + rows.len();
        if self.rows.len() < needed {
            self.resize(needed);
        }
        self.edit(Edit::Place { at, rows });
    }

    /// Lets go of the held rows further than `far` top rows from the top rows `first..=last`.
    pub(crate) fn trim(&mut self, first: usize, last: usize, far: usize) {
        let tops: Vec<usize> = self.tops().map(|(at, _)| at).collect();
        let before = self.rows.before;
        let keep_from = first.saturating_sub(far).saturating_sub(before);
        let keep_to = (last + far + 1).saturating_sub(before).min(tops.len());
        if keep_from >= keep_to {
            return;
        }
        if keep_to < tops.len() {
            self.close_from(tops[keep_to]);
            self.edit(Edit::Drop(End::Bottom, tops.len() - keep_to));
        }
        if keep_from > 0 {
            for at in tops[..keep_from].iter().rev() {
                self.set_children(*at, Vec::new());
            }
            self.edit(Edit::Drop(End::Top, keep_from));
        }
    }

    /// Lets go of every held row: they are only counted.
    fn unhold(&mut self) {
        self.close_from(0);
        self.edit(Edit::Drop(End::Bottom, self.rows.held.len()));
    }

    /// Takes away what is under every held row from `from` on.
    fn close_from(&mut self, from: usize) {
        for at in (from..self.rows.held.len()).rev() {
            if self.rows.held.get(at).is_some_and(|row| !row.child()) {
                self.set_children(at, Vec::new());
            }
        }
    }

    /// With nothing held, makes the list `total` rows long, at its end.
    fn resize(&mut self, total: usize) {
        let now = self.rows.len();
        self.edit(Edit::Grow(End::Bottom, total.saturating_sub(now)));
        self.edit(Edit::Shrink(End::Bottom, now.saturating_sub(total)));
    }

    /// `rows` are what is under the held top row at `at` now.
    pub(crate) fn set_children(&mut self, at: usize, rows: Vec<Rc<R>>) {
        let old: Vec<R::Id> = self
            .rows
            .children(at)
            .iter()
            .map(|row| row.id().clone())
            .collect();
        let new: Vec<R::Id> = rows.iter().map(|row| row.id().clone()).collect();
        let was = !old.is_empty();
        let is = !new.is_empty();
        // From the end, so that the places before stay right.
        let mut kept = common(&old, &new);
        let mut rows = rows;
        let (mut from, mut to) = (old.len(), new.len());
        loop {
            let pair = kept.pop();
            let (old_from, new_from) = pair.map_or((0, 0), |(old, new)| (old + 1, new + 1));
            self.edit(Edit::Remove {
                at: at + 1 + old_from,
                count: from - old_from,
            });
            self.edit(Edit::Insert {
                at: at + 1 + old_from,
                rows: rows.split_off(new_from),
            });
            debug_assert!(to >= new_from);
            let Some((old_at, new_at)) = pair else {
                break;
            };
            let row = rows.split_off(new_at);
            if row
                .first()
                .is_some_and(|row| **row != *self.rows.held[at + 1 + old_at])
            {
                self.edit(Edit::Update {
                    at: at + 1 + old_at,
                    rows: row,
                });
            }
            (from, to) = (old_at, new_at);
        }
        // Whether something is under it is part of what the row shows.
        if was != is {
            self.touch(at);
        }
    }

    /// The held row at `at` shows something else, though its data is the same.
    pub(crate) fn touch(&mut self, at: usize) {
        if let Some(row) = self.rows.held.get(at).cloned() {
            self.edit(Edit::Update {
                at,
                rows: vec![row],
            });
        }
    }

    /// Gives every held row the data `renew` makes of it (and of the top row before it); `None`
    /// keeps it.
    pub(crate) fn renew(&mut self, mut renew: impl FnMut(&R, Option<&R>) -> Option<R>) {
        let mut previous: Option<Rc<R>> = None;
        for at in 0..self.rows.held.len() {
            let row = Rc::clone(&self.rows.held[at]);
            let row = match renew(&row, previous.as_deref()) {
                Some(new) if new != *row => {
                    let new = Rc::new(new);
                    self.edit(Edit::Update {
                        at,
                        rows: vec![Rc::clone(&new)],
                    });
                    new
                }
                _ => row,
            };
            if !row.child() {
                previous = Some(row);
            }
        }
    }
}

/// A step that turns the rows shown into new ones; positions are those of the moment it is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step<R> {
    Remove { first: usize, count: usize },
    Insert { first: usize, rows: Vec<R> },
    Change { at: usize, row: R },
}

/// How `old` becomes `new`, in ranges: what stays keeps its place. A row is the same when its `key` is.
pub(crate) fn plan<R: Clone + PartialEq, K: Eq + Hash>(
    old: &[R],
    new: &[R],
    key: impl Fn(&R) -> K,
) -> Vec<Step<R>> {
    let keys = |rows: &[R]| rows.iter().map(&key).collect::<Vec<_>>();
    let stay = common(&keys(old), &keys(new));
    let mut steps = Vec::new();
    // From the end, so that the places before stay what they were.
    let mut end = (old.len(), new.len());
    let bounds = stay
        .iter()
        .rev()
        .map(|&(from, to)| (Some(from), Some(to)))
        .chain([(None, None)]);
    for (from, to) in bounds {
        let after = |at: Option<usize>| at.map_or(0, |at| at + 1);
        let (first, first_new) = (after(from), after(to));
        if first < end.0 {
            steps.push(Step::Remove {
                first,
                count: end.0 - first,
            });
        }
        if first_new < end.1 {
            steps.push(Step::Insert {
                first,
                rows: new[first_new..end.1].to_vec(),
            });
        }
        end = (from.unwrap_or(0), to.unwrap_or(0));
    }
    for (from, to) in stay {
        if old[from] != new[to] {
            steps.push(Step::Change {
                at: to,
                row: new[to].clone(),
            });
        }
    }
    steps
}

/// The longest run of ids that `old` and `new` have in the same order, as pairs of their places:
/// what moved between two readings of a list is the least it can be.
pub(crate) fn common<K: Eq + Hash>(old: &[K], new: &[K]) -> Vec<(usize, usize)> {
    let places: HashMap<&K, usize> = new.iter().enumerate().map(|(at, id)| (id, at)).collect();
    let pairs: Vec<(usize, usize)> = old
        .iter()
        .enumerate()
        .filter_map(|(from, id)| Some((from, *places.get(id)?)))
        .collect();
    // The longest increasing run (patience sorting): `ends[n]` is the pair a run of n + 1 pairs
    // ends with at best, `back` the pair before each.
    let mut ends: Vec<usize> = Vec::new();
    let mut back: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
    for (index, (_, to)) in pairs.iter().enumerate() {
        let length = ends.partition_point(|end| pairs[*end].1 < *to);
        back.push(length.checked_sub(1).map(|before| ends[before]));
        if length == ends.len() {
            ends.push(index);
        } else {
            ends[length] = index;
        }
    }
    let mut run = Vec::with_capacity(ends.len());
    let mut at = ends.last().copied();
    while let Some(index) = at {
        run.push(pairs[index]);
        at = back[index];
    }
    run.reverse();
    run
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Item {
        id: u32,
        child: bool,
        text: u32,
    }

    impl Row for Item {
        type Id = u32;

        fn id(&self) -> &u32 {
            &self.id
        }

        fn child(&self) -> bool {
            self.child
        }
    }

    fn top(id: u32) -> Rc<Item> {
        Rc::new(Item {
            id,
            child: false,
            text: 0,
        })
    }

    fn under(id: u32) -> Rc<Item> {
        Rc::new(Item {
            id,
            child: true,
            text: 0,
        })
    }

    fn tops(ids: impl IntoIterator<Item = u32>) -> Vec<Rc<Item>> {
        ids.into_iter().map(top).collect()
    }

    /// The ids in every place: `None` for a row that is only counted, children negative.
    fn seen(rows: &Rows<Item>) -> Vec<Option<i64>> {
        (0..rows.len())
            .map(|index| {
                rows.get(index).map(|row| {
                    let id = i64::from(row.id);
                    if row.child { -id } else { id }
                })
            })
            .collect()
    }

    /// What a model that only hears the signals knows: replays `edits` on `rows` and checks that
    /// each one's signal says exactly what it did.
    fn replay(rows: &mut Rows<Item>, edits: &[Edit<Item>]) -> Vec<Signal> {
        let mut signals = Vec::new();
        for edit in edits {
            let before = seen(rows);
            let signal = rows.signal(edit);
            rows.apply(edit);
            let after = seen(rows);
            match signal {
                Signal::Inserted { first, count } => {
                    assert_eq!(after.len(), before.len() + count, "{edit:?}");
                    assert_eq!(after[..first], before[..first], "{edit:?}");
                    assert_eq!(after[first + count..], before[first..], "{edit:?}");
                }
                Signal::Removed { first, count } => {
                    assert_eq!(after.len() + count, before.len(), "{edit:?}");
                    assert_eq!(after[..first], before[..first], "{edit:?}");
                    assert_eq!(after[first..], before[first + count..], "{edit:?}");
                }
                Signal::Changed { first, count } => {
                    assert_eq!(after.len(), before.len(), "{edit:?}");
                    assert_eq!(after[..first], before[..first], "{edit:?}");
                    assert_eq!(after[first + count..], before[first + count..], "{edit:?}");
                }
            }
            signals.push(signal);
        }
        signals
    }

    fn filled(rows: Vec<Rc<Item>>, total: usize) -> Planned<Item> {
        let mut planned = Planned::default();
        planned.replace(rows, total);
        planned.take();
        planned
    }

    #[test]
    fn a_new_list_is_one_removal_and_ranges_of_rows() {
        let mut planned = filled(tops(1..=3), 5);
        let mut shown = Rows::default();
        shown.apply(&Edit::Insert {
            at: 0,
            rows: tops(1..=3),
        });
        shown.apply(&Edit::Grow(End::Bottom, 2));
        planned.replace(tops([9, 8]), 100_000);
        let signals = replay(&mut shown, &planned.take());
        assert_eq!(
            signals,
            [
                Signal::Removed { first: 0, count: 3 },
                Signal::Removed { first: 0, count: 2 },
                Signal::Inserted { first: 0, count: 2 },
                Signal::Inserted {
                    first: 2,
                    count: 99_998
                },
            ]
        );
        assert_eq!(shown.len(), 100_000);
        assert_eq!(&shown, planned.rows());
    }

    #[test]
    fn new_mail_at_the_top_is_only_inserted() {
        let mut planned = filled(tops(1..=4), 10);
        planned.refresh(0, tops([7, 1, 2, 3, 4]), 11);
        assert_eq!(
            planned.take(),
            [Edit::Insert {
                at: 0,
                rows: tops([7])
            }]
        );
    }

    #[test]
    fn mail_that_came_far_above_moves_the_held_rows_down() {
        let mut planned = filled(Vec::new(), 1000);
        planned.place(500, tops(1..=4));
        planned.take();
        // Two came above; the window was read from 498 on.
        planned.refresh(498, tops([90, 91, 92, 93, 1, 2, 3, 4, 5, 6]), 1002);
        assert_eq!(
            planned.take(),
            [
                Edit::Grow(End::Top, 2),
                Edit::Load(End::Top, tops([90, 91, 92, 93])),
                Edit::Load(End::Bottom, tops([5, 6])),
            ]
        );
        assert_eq!(planned.rows().len(), 1002);
        assert_eq!(planned.rows().before(), 498);
    }

    #[test]
    fn rows_gone_new_and_changed_in_the_middle_keep_what_is_under_the_others() {
        let mut planned = filled(tops(1..=5), 5);
        planned.set_children(1, vec![under(21), under(22)]);
        planned.take();
        let mut shown = Rows::default();
        shown.apply(&Edit::Insert {
            at: 0,
            rows: tops(1..=5),
        });
        shown.apply(&Edit::Insert {
            at: 2,
            rows: vec![under(21), under(22)],
        });
        assert_eq!(&shown, planned.rows());
        let changed = Rc::new(Item {
            id: 2,
            child: false,
            text: 5,
        });
        let window = vec![top(1), top(8), changed, top(4), top(5), top(9)];
        planned.refresh(0, window, 6);
        replay(&mut shown, &planned.take());
        assert_eq!(&shown, planned.rows());
        assert_eq!(
            seen(&shown),
            [1, 8, 2, -21, -22, 4, 5, 9].map(Some).to_vec()
        );
        assert_eq!(shown.get(2).map(|row| row.text), Some(5));
        assert!(shown.open(2));
        assert!(!shown.open(0));
        assert!(!shown.open(3), "a child is never open");
    }

    #[test]
    fn a_list_with_nothing_in_common_changes_in_place() {
        let mut planned = filled(tops(1..=3), 6);
        planned.set_children(0, vec![under(11)]);
        planned.take();
        planned.refresh(0, tops([7, 8, 9]), 4);
        let edits = planned.take();
        assert_eq!(seen(planned.rows()), [Some(7), Some(8), Some(9), None]);
        assert!(
            !edits.iter().any(|edit| matches!(edit, Edit::Insert { .. })),
            "{edits:?}"
        );
        // And to nothing at all.
        planned.refresh(0, Vec::new(), 0);
        assert_eq!(planned.rows().len(), 0);
    }

    #[test]
    fn reading_on_follows_what_the_window_says_about_the_ends() {
        let mut planned = filled(tops(1..=2), 5);
        planned.extend(End::Bottom, tops([3, 4]), true);
        assert_eq!(planned.rows().len(), 5);
        // The list turned out shorter,
        planned.extend(End::Bottom, Vec::new(), false);
        assert_eq!(planned.rows().len(), 4);
        // and longer than it was counted.
        planned.extend(End::Bottom, tops([5, 6]), true);
        assert_eq!(planned.rows().len(), 7);
        let mut planned = filled(Vec::new(), 9);
        planned.place(4, tops([5]));
        planned.extend(End::Top, tops([3, 4]), false);
        assert_eq!(planned.rows().before(), 0);
        assert_eq!(planned.rows().len(), 7);
    }

    #[test]
    fn far_rows_are_let_go_with_what_is_under_them() {
        let mut planned = filled(tops(0..20), 20);
        planned.set_children(18, vec![under(51)]);
        planned.set_children(1, vec![under(50)]);
        planned.take();
        planned.trim(8, 10, 2);
        assert_eq!(planned.rows().len(), 20);
        assert_eq!(planned.rows().before(), 6);
        assert_eq!(planned.rows().held().len(), 7);
        // Nothing near is held: nothing changes.
        planned.take();
        planned.trim(18, 19, 1);
        assert_eq!(planned.take(), []);
    }

    #[test]
    fn a_row_knows_which_top_row_it_belongs_to() {
        let mut planned = filled(Vec::new(), 10);
        planned.place(3, tops([1, 2, 3]));
        planned.set_children(1, vec![under(21), under(22)]);
        let rows = planned.rows();
        let tops: Vec<usize> = (0..rows.len()).map(|index| rows.top_of(index)).collect();
        assert_eq!(tops, [0, 1, 2, 3, 4, 4, 4, 5, 6, 7, 8, 9]);
        assert_eq!(rows.tops(), 10);
    }

    #[test]
    fn a_place_follows_its_row() {
        let inserted = Signal::Inserted { first: 3, count: 2 };
        assert_eq!(inserted.follow(2), Ok(2));
        assert_eq!(inserted.follow(3), Ok(5));
        let removed = Signal::Removed { first: 3, count: 2 };
        assert_eq!(removed.follow(2), Ok(2));
        assert_eq!(removed.follow(4), Err(3));
        assert_eq!(removed.follow(5), Ok(3));
        assert_eq!(Signal::Changed { first: 0, count: 9 }.follow(4), Ok(4));
    }

    #[test]
    fn data_can_be_made_again_from_the_row_above() {
        let mut planned = filled(tops([1, 2, 2, 3]), 4);
        planned.renew(|row, above| {
            Some(Item {
                text: u32::from(above.is_none_or(|above| above.id != row.id)),
                ..row.clone()
            })
        });
        let texts: Vec<u32> = planned.rows().held().iter().map(|row| row.text).collect();
        assert_eq!(texts, [1, 1, 0, 1]);
        assert_eq!(planned.take().len(), 3, "only what changed is told");
    }

    /// A list of distinct ids, and a window of it.
    fn list() -> impl Strategy<Value = Vec<u32>> {
        proptest::collection::vec(0..60_u32, 0..40).prop_map(|mut ids| {
            let mut met = std::collections::HashSet::new();
            ids.retain(|id| met.insert(*id));
            ids
        })
    }

    proptest! {
        /// However a list changes, reading it again gives the list as it is, every edit's signal
        /// says what it did, and children stay with rows that stayed.
        #[test]
        fn a_refresh_gives_the_list_as_it_is(
            old in list(),
            new in list(),
            held in (0..40_usize, 0..40_usize),
            read in (0..40_usize, 0..40_usize),
            opened in proptest::collection::vec(0..40_usize, 0..4),
        ) {
            let window = |ids: &[u32], (at, count): (usize, usize)| {
                let at = at.min(ids.len());
                (at, tops(ids[at..ids.len().min(at + count)].iter().copied()))
            };
            let mut planned: Planned<Item> = Planned::default();
            planned.replace(Vec::new(), old.len());
            let (at, rows) = window(&old, held);
            planned.place(at, rows);
            for at in opened {
                if planned.rows().held().get(at).is_some_and(|row| !row.child()) {
                    let id = planned.rows().held()[at].id;
                    planned.set_children(at, vec![under(id + 100), under(id + 200)]);
                }
            }
            let mut shown = Rows::default();
            replay(&mut shown, &planned.take());
            prop_assert_eq!(&shown, planned.rows());

            let (start, rows) = window(&new, read);
            let count = rows.len();
            planned.refresh(start, rows, new.len());
            replay(&mut shown, &planned.take());
            prop_assert_eq!(&shown, planned.rows());
            prop_assert_eq!(shown.tops(), new.len());
            // The rows held are the list's own at their places.
            let mut parent = None;
            for index in 0..shown.len() {
                if let Some(row) = shown.get(index) {
                    if row.child {
                        prop_assert!(parent == Some(row.id % 100));
                    } else {
                        prop_assert_eq!(new[shown.top_of(index)], row.id);
                        parent = Some(row.id);
                    }
                }
            }
            prop_assert!(shown.held_tops() >= count);
        }

        #[test]
        fn what_two_lists_have_in_common_is_in_order_in_both(old in list(), new in list()) {
            let pairs = common(&old, &new);
            for (from, to) in &pairs {
                prop_assert_eq!(old[*from], new[*to]);
            }
            prop_assert!(pairs.windows(2).all(|two| two[0].0 < two[1].0 && two[0].1 < two[1].1));
            prop_assert_eq!(pairs.is_empty(), !old.iter().any(|id| new.contains(id)));
        }

        #[test]
        fn what_is_under_a_row_follows_too(old in list(), new in list()) {
            let mut planned = filled(tops([1000, 1001]), 2);
            planned.set_children(0, old.iter().copied().map(under).collect());
            let mut shown = Rows::default();
            shown.apply(&Edit::Insert { at: 0, rows: tops([1000, 1001]) });
            replay(&mut shown, &planned.take());
            planned.set_children(0, new.iter().copied().map(under).collect());
            replay(&mut shown, &planned.take());
            prop_assert_eq!(&shown, planned.rows());
            let ids: Vec<u32> = shown.children(0).iter().map(|row| row.id).collect();
            prop_assert_eq!(ids, new);
        }
    }
}
