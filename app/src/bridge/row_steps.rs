//! Showing a new state of a small list on a Qt model as rows that go, come and change, never as a
//! reset: what is focused, chosen or half played stays. Plain Rust; [`replay!`](replay) plays the
//! steps on an object with Qt's notifications around them.

use std::hash::Hash;

use super::list_rows::common;

/// One step from the old rows to the new ones, to be made in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step<R> {
    Remove { first: usize, count: usize },
    Insert { first: usize, rows: Vec<R> },
    Change { at: usize, row: R },
}

/// The steps that make `new` of `old`; `key` says which rows are the same one.
pub(crate) fn steps<R: Clone + PartialEq, K: Eq + Hash>(
    old: &[R],
    new: &[R],
    key: impl Fn(&R) -> K,
) -> Vec<Step<R>> {
    let keys = |rows: &[R]| rows.iter().map(&key).collect::<Vec<_>>();
    let kept = common(&keys(old), &keys(new));
    let mut steps = Vec::new();
    // From the end, so that the places before stay right.
    let (mut from, mut to) = (old.len(), new.len());
    for pair in kept.iter().rev().map(Some).chain([None]) {
        let (old_from, new_from) = pair.map_or((0, 0), |(old, new)| (old + 1, new + 1));
        if from > old_from {
            steps.push(Step::Remove {
                first: old_from,
                count: from - old_from,
            });
        }
        if to > new_from {
            steps.push(Step::Insert {
                first: old_from,
                rows: new[new_from..to].to_vec(),
            });
        }
        if let Some((old_at, new_at)) = pair {
            if old[*old_at] != new[*new_at] {
                steps.push(Step::Change {
                    at: *old_at,
                    row: new[*new_at].clone(),
                });
            }
            (from, to) = (*old_at, *new_at);
        }
    }
    steps
}

pub(crate) fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

/// The roles of a list model, from `Qt::UserRole` (256) on, by their QML names.
pub(crate) fn role_names(
    names: &[&str],
) -> cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray> {
    let mut roles = cxx_qt_lib::QHash::<cxx_qt_lib::QHashPair_i32_QByteArray>::default();
    for (role, name) in (FIRST_ROLE..).zip(names) {
        roles.insert(role, cxx_qt_lib::QByteArray::from(*name));
    }
    roles
}

pub(crate) const FIRST_ROLE: i32 = 256;

/// Plays `steps` on the model `$object`, whose rows are in its field `rows`.
macro_rules! replay {
    ($object:ident, $steps:expr) => {{
        let root = cxx_qt_lib::QModelIndex::default();
        for step in $steps {
            // SAFETY: each begin call is paired with its end call right after the rows change, with
            // the ranges `steps` keeps in the rows; none is empty.
            unsafe {
                match step {
                    $crate::bridge::row_steps::Step::Remove { first, count } => {
                        $object.as_mut().begin_remove_rows(
                            &root,
                            $crate::bridge::row_steps::qt_index(first),
                            $crate::bridge::row_steps::qt_index(first + count - 1),
                        );
                        $object.as_mut().rust_mut().rows.drain(first..first + count);
                        $object.as_mut().end_remove_rows();
                    }
                    $crate::bridge::row_steps::Step::Insert { first, rows } => {
                        $object.as_mut().begin_insert_rows(
                            &root,
                            $crate::bridge::row_steps::qt_index(first),
                            $crate::bridge::row_steps::qt_index(first + rows.len() - 1),
                        );
                        $object.as_mut().rust_mut().rows.splice(first..first, rows);
                        $object.as_mut().end_insert_rows();
                    }
                    $crate::bridge::row_steps::Step::Change { at, row } => {
                        $object.as_mut().rust_mut().rows[at] = row;
                        let at = $object.index($crate::bridge::row_steps::qt_index(at), 0, &root);
                        $object
                            .as_mut()
                            .data_changed(&at, &at, &cxx_qt_lib::QVector::default());
                    }
                }
            }
        }
    }};
}
pub(crate) use replay;

#[cfg(test)]
mod tests {
    use super::*;

    fn play(old: &[(u8, u8)], new: &[(u8, u8)]) -> Vec<Step<(u8, u8)>> {
        let steps = steps(old, new, |row| row.0);
        let mut rows = old.to_vec();
        for step in &steps {
            match step.clone() {
                Step::Remove { first, count } => {
                    assert!(count > 0);
                    rows.drain(first..first + count);
                }
                Step::Insert { first, rows: come } => {
                    assert!(!come.is_empty());
                    rows.splice(first..first, come);
                }
                Step::Change { at, row } => rows[at] = row,
            }
        }
        assert_eq!(rows, new);
        steps
    }

    #[test]
    fn the_steps_lead_from_one_list_to_the_other() {
        assert!(play(&[(1, 0), (2, 0)], &[(1, 0), (2, 0)]).is_empty());
        assert_eq!(play(&[(1, 0), (2, 0), (3, 0)], &[(1, 0), (3, 0)]).len(), 1);
        assert_eq!(
            play(&[(1, 0)], &[(1, 5)]),
            [Step::Change { at: 0, row: (1, 5) }]
        );
        play(&[], &[(1, 0), (2, 0)]);
        play(&[(1, 0), (2, 0)], &[]);
        play(&[(1, 0), (2, 0), (3, 0)], &[(3, 1), (4, 0), (1, 0)]);
    }
}
