//! The rows of a long list as its model holds them (ARCHITECTURE §9.15): how many there are of each piece, and in full only the rows in
//! sight and those beside them. Every other row is known by its number alone, so that a list of 50,000 people costs what the screen shows.

use std::collections::BTreeMap;
use std::ops::Range;

use super::contacts_view::Line;

/// Rows of one kind after each other: the people under a letter, or the letter itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) piece: &'static str,
    pub(crate) letter: String,
    pub(crate) count: u32,
}

/// The rows of the model.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Rows {
    runs: Vec<Run>,
    built: BTreeMap<u32, Line>,
}

/// How rows become others: from which one on, how many go and how many come in their place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) at: u32,
    pub(crate) gone: u32,
    pub(crate) come: u32,
}

fn add(runs: &mut Vec<Run>, run: &Run, count: u32) {
    if count == 0 {
        return;
    }
    match runs.last_mut() {
        Some(last) if last.is_like(run) => last.count += count,
        _ => runs.push(Run {
            count,
            ..run.clone()
        }),
    }
}

/// How many rows are alike, at most `most`.
fn alike<'a>(
    one: impl Iterator<Item = &'a Run>,
    other: impl Iterator<Item = &'a Run>,
    most: u32,
) -> u32 {
    let mut rows = 0;
    for (one, other) in one.zip(other) {
        if !one.is_like(other) {
            break;
        }
        rows += one.count.min(other.count);
        if one.count != other.count {
            break;
        }
    }
    rows.min(most)
}

impl Run {
    fn is_like(&self, other: &Self) -> bool {
        (self.piece, &self.letter) == (other.piece, &other.letter)
    }

    /// What a row says as long as it is known by its number alone. A letter says all it has to.
    fn line(&self) -> Line {
        Line {
            piece: self.piece,
            is_here: self.piece == "letter",
            letter: self.letter.clone(),
            ..Line::default()
        }
    }
}

impl Rows {
    /// Runs after each other, and the rows that are known in full.
    pub(crate) fn new(
        runs: impl IntoIterator<Item = Run>,
        built: impl IntoIterator<Item = (u32, Line)>,
    ) -> Self {
        let mut rows = Self::default();
        for run in runs {
            add(&mut rows.runs, &run, run.count);
        }
        rows.built = built.into_iter().collect();
        rows
    }

    pub(crate) fn count(&self) -> u32 {
        self.runs.iter().map(|run| run.count).sum()
    }

    /// How many rows are held in full.
    pub(crate) fn built(&self) -> usize {
        self.built.len()
    }

    /// What a row says, and asks `cell` about it.
    pub(crate) fn read<T>(&self, row: u32, cell: impl FnOnce(&Line) -> T) -> Option<T> {
        if let Some(line) = self.built.get(&row) {
            return Some(cell(line));
        }
        let mut end = 0;
        let run = self.runs.iter().find(|run| {
            end += run.count;
            row < end
        })?;
        Some(cell(&run.line()))
    }

    /// Which rows come and go on the way to `next`.
    pub(crate) fn change(&self, next: &Self) -> Change {
        let (old, new) = (self.count(), next.count());
        let head = alike(self.runs.iter(), next.runs.iter(), old.min(new));
        let most = old.min(new) - head;
        let tail = alike(self.runs.iter().rev(), next.runs.iter().rev(), most);
        Change {
            at: head,
            gone: old - tail - head,
            come: new - tail - head,
        }
    }

    /// The runs of these rows.
    fn part(&self, rows: &Range<u32>, into: &mut Vec<Run>) {
        let mut first = 0;
        for run in &self.runs {
            let end = first + run.count;
            let (from, to) = (rows.start.max(first), rows.end.min(end));
            add(into, run, to.saturating_sub(from));
            first = end;
        }
    }

    /// Without the rows that go; the others keep what they say.
    pub(crate) fn without(&self, change: Change) -> Self {
        let Change { at, gone, .. } = change;
        let mut runs = Vec::new();
        self.part(&(0..at), &mut runs);
        self.part(&(at + gone..self.count()), &mut runs);
        let stay = self
            .built
            .iter()
            .filter(|(row, _)| !(at..at + gone).contains(*row));
        let built = stay
            .map(|(row, line)| (if *row < at { *row } else { *row - gone }, line.clone()))
            .collect();
        Self { runs, built }
    }

    /// With the rows that come, as they are in `next`; the others keep what they say.
    pub(crate) fn with(&self, change: Change, next: &Self) -> Self {
        let Change { at, come, .. } = change;
        let old = self.built.iter();
        let old = old.map(|(row, line)| (if *row < at { *row } else { *row + come }, line.clone()));
        let new = next.built.range(at..at + come);
        let new = new.map(|(row, line)| (*row, line.clone()));
        Self {
            runs: next.runs.clone(),
            built: old.chain(new).collect(),
        }
    }

    /// Where the words differ in as many rows: from a row to the last one beside it.
    pub(crate) fn differing(&self, next: &Self, change: Change) -> Vec<(u32, u32)> {
        let mut rows: Vec<u32> = self
            .built
            .keys()
            .chain(next.built.keys())
            .copied()
            .collect();
        // Other pieces in the same places.
        if change.gone == change.come {
            rows.extend(change.at..change.at + change.gone);
        }
        rows.sort_unstable();
        rows.dedup();
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for row in rows {
            let is_same = self.read(row, |old| next.read(row, |new| old == new));
            if is_same.flatten() == Some(true) || row >= next.count() {
                continue;
            }
            match ranges.last_mut() {
                Some((_, last)) if *last + 1 == row => *last = row,
                _ => ranges.push((row, row)),
            }
        }
        ranges
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::super::values::changed_rows;
    use super::{Change, Line, Rows, Run};

    fn run(letter: u8, count: u32) -> Run {
        let is_letter = letter.is_multiple_of(2);
        Run {
            piece: if is_letter { "letter" } else { "person" },
            letter: if is_letter {
                char::from(b'A' + letter).to_string()
            } else {
                String::new()
            },
            count,
        }
    }

    fn said(name: &str) -> Line {
        Line {
            piece: "person",
            is_here: true,
            name: name.to_owned(),
            ..Line::default()
        }
    }

    fn all(rows: &Rows) -> Vec<Line> {
        (0..rows.count())
            .map(|row| rows.read(row, Clone::clone).expect("it is one of them"))
            .collect()
    }

    fn shape(rows: &Rows) -> Vec<(&'static str, String)> {
        let line = |line: Line| (line.piece, line.letter);
        all(rows).into_iter().map(line).collect()
    }

    /// Does to a plain list what the model tells Qt, and what the rows do on the way.
    fn walk(old: &Rows, next: &Rows) {
        let change = old.change(next);
        let (mut shown, mut now) = (all(old), old.clone());
        if change.gone != change.come {
            let at = change.at as usize;
            now = old.without(change);
            shown.drain(at..at + change.gone as usize);
            assert_eq!(all(&now), shown, "the others keep what they say");
            now = now.with(change, next);
            let come = &all(next)[at..at + change.come as usize];
            shown.splice(at..at, come.iter().cloned());
            assert_eq!(all(&now), shown);
        }
        let words = all(next);
        for (first, last) in now.differing(next, change) {
            for row in first as usize..=last as usize {
                assert_ne!(shown[row], words[row], "only what differs is told");
                shown[row].clone_from(&words[row]);
            }
        }
        assert_eq!(shown, words, "everything that differs is told");
    }

    #[test]
    fn a_row_outside_says_only_what_it_is() {
        let rows = Rows::new([run(0, 1), run(1, 3)], [(2, said("Lena"))]);
        assert_eq!((rows.count(), rows.built()), (4, 1));
        assert_eq!(
            rows.read(0, |line| line.letter.clone()),
            Some("A".to_owned())
        );
        assert_eq!(
            rows.read(1, |line| (line.piece, line.is_here)),
            Some(("person", false))
        );
        assert_eq!(
            rows.read(2, |line| line.name.clone()),
            Some("Lena".to_owned())
        );
        assert_eq!(rows.read(4, |line| line.is_here), None);
    }

    #[test]
    fn one_who_comes_moves_the_others_with_their_words() {
        let old = Rows::new(
            [run(0, 1), run(1, 3)],
            [(1, said("Anna")), (3, said("Axel"))],
        );
        let new = [(1, said("Anna")), (3, said("Anton")), (4, said("Axel"))];
        let next = Rows::new([run(0, 1), run(1, 4)], new);
        let change = old.change(&next);
        // Among people any place is as good: it is the last of them.
        assert_eq!(
            change,
            Change {
                at: 4,
                gone: 0,
                come: 1
            }
        );
        walk(&old, &next);
        walk(&next, &old);
        // Far away in the same list: the rows left and the rows reached are told, not what lies between.
        let there = Rows::new([run(1, 50_000)], [(3, said("Anna"))]);
        let here = Rows::new([run(1, 50_000)], [(49_000, said("Zoe"))]);
        let none = there.change(&here);
        assert_eq!(there.differing(&here, none), [(3, 3), (49_000, 49_000)]);
    }

    fn any_rows() -> impl Strategy<Value = Rows> {
        let runs = proptest::collection::vec((0..4_u8, 0..4_u32), 0..5);
        let built = proptest::collection::btree_map(0..20_u32, 0..3_u8, 0..6);
        (runs, built).prop_map(|(runs, built)| {
            let runs: Vec<Run> = runs
                .into_iter()
                .map(|(kind, count)| run(kind, count))
                .collect();
            let count = runs.iter().map(|run| run.count).sum::<u32>();
            let built = built.into_iter().filter(|(row, _)| *row < count);
            let bare = Rows::new(runs.clone(), []);
            let built: Vec<(u32, Line)> = built
                .map(|(row, name)| {
                    let mut line = bare.read(row, Clone::clone).expect("it is one of them");
                    line.name = name.to_string();
                    (row, line)
                })
                .collect();
            Rows::new(runs, built)
        })
    }

    proptest! {
        #[test]
        fn what_qt_is_told_makes_the_next_rows(old in any_rows(), next in any_rows()) {
            walk(&old, &next);
            let change = old.change(&next);
            let told = (change.at as usize, change.gone as usize, change.come as usize);
            prop_assert_eq!(told, changed_rows(&shape(&old), &shape(&next)));
        }
    }
}
