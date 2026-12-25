//! How labels are nested: Gmail knows only their names, and "Travel/Norway" lies in "Travel".

use std::collections::HashMap;

/// A label as it stands in a list of nested ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NestedLabel {
    /// Which of the names it is.
    pub index: usize,
    /// How many of the others it is under.
    pub depth: usize,
    /// Its name without that of the one it is under.
    pub name: String,
    /// The one it is under.
    pub parent: Option<usize>,
}

/// `names` in the order of a tree. A parent that is not among them is not made up: its children stand under the nearest one that is, with the
/// rest of their name.
#[must_use]
pub fn nest(names: &[&str]) -> Vec<NestedLabel> {
    // Gmail takes no two labels that differ only in case, so a parent may be written otherwise than in its child's name.
    let keys: Vec<Vec<String>> = names
        .iter()
        .map(|name| name.split('/').map(str::to_lowercase).collect())
        .collect();
    let places: HashMap<&[String], usize> = keys
        .iter()
        .enumerate()
        .map(|(index, key)| (key.as_slice(), index))
        .collect();
    let mut order: Vec<usize> = (0..names.len()).collect();
    // By their parts: "Travel 2026" stands after everything in "Travel".
    order.sort_by(|one, other| keys[*one].cmp(&keys[*other]));
    let mut depths: HashMap<usize, usize> = HashMap::new();
    order
        .into_iter()
        .map(|index| {
            let key = &keys[index];
            let above = (1..key.len())
                .rev()
                .find_map(|parts| Some((parts, *places.get(&key[..parts])?)));
            let depth = above.map_or(0, |(_, parent)| {
                // It came before: its name is the shorter one.
                depths.get(&parent).map_or(0, |depth| depth + 1)
            });
            depths.insert(index, depth);
            let parts = above.map_or(0, |(parts, _)| parts);
            NestedLabel {
                index,
                depth,
                name: names[index]
                    .split('/')
                    .skip(parts)
                    .collect::<Vec<_>>()
                    .join("/"),
                parent: above.map(|(_, parent)| parent),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn tree(names: &[&str]) -> Vec<(usize, String)> {
        let rows = nest(names).into_iter();
        rows.map(|row| (row.depth, row.name)).collect()
    }

    fn row(depth: usize, name: &str) -> (usize, String) {
        (depth, name.to_owned())
    }

    #[test]
    fn a_label_lies_in_the_one_its_name_begins_with() {
        assert_eq!(
            tree(&[
                "Travel 2026",
                "Travel",
                "travel/Norway/Oslo",
                "Travel/Norway",
                "Receipts"
            ]),
            [
                row(0, "Receipts"),
                row(0, "Travel"),
                row(1, "Norway"),
                row(2, "Oslo"),
                row(0, "Travel 2026"),
            ]
        );
    }

    #[test]
    fn no_parent_is_made_up() {
        assert_eq!(tree(&["Travel/Norway"]), [row(0, "Travel/Norway")]);
        // The one between is missing.
        assert_eq!(
            tree(&["Travel/Norway/Oslo", "Travel"]),
            [row(0, "Travel"), row(1, "Norway/Oslo")]
        );
        assert_eq!(
            tree(&["/", "a/", "a", "/b"]),
            [row(0, "/"), row(0, "/b"), row(0, "a"), row(1, "")]
        );
        assert_eq!(tree(&[]), []);
    }

    proptest! {
        #[test]
        fn every_label_is_there_once_under_one_that_came_before(
            names in proptest::collection::vec("[aAb/ ]{1,6}", 0..12)
        ) {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let rows = nest(&names);
            let mut seen: Vec<usize> = Vec::new();
            for row in &rows {
                if let Some(parent) = row.parent {
                    prop_assert!(seen.contains(&parent));
                    prop_assert!(names[row.index].ends_with(&row.name));
                } else {
                    prop_assert_eq!(&row.name, names[row.index]);
                    prop_assert_eq!(row.depth, 0);
                }
                seen.push(row.index);
            }
            seen.sort_unstable();
            prop_assert_eq!(seen, (0..names.len()).collect::<Vec<_>>());
        }
    }
}
