//! An account's labels as rows of a list one chooses from: as a tree, or what fits what is typed (DESIGN §3.35, §3.36). Plain Rust,
//! tested without Qt.

use cxx_qt_lib::QVariant;
use my_mail_core::{Category, LabelId, category_colour_id, nest};

use super::shortcuts_view::{found, marks};
use super::values::{list, object, text};

/// One of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LabelRow {
    /// `None` for the top, which is no label.
    pub(crate) id: Option<LabelId>,
    /// Its name under the label it is in, or its whole name when something is typed.
    pub(crate) name: String,
    pub(crate) depth: i32,
    pub(crate) colour: &'static str,
    /// It has a row in the folder list.
    pub(crate) shown: bool,
    pub(crate) marks: String,
    /// Its whole name.
    pub(crate) spoken_name: String,
}

impl LabelRow {
    /// The place that is no label, with the words for it.
    pub(crate) fn top(words: String) -> Self {
        Self {
            id: None,
            name: words.clone(),
            depth: 0,
            colour: "",
            shown: false,
            marks: String::new(),
            spoken_name: words,
        }
    }
}

/// The rows of `labels` for `query`.
pub(crate) fn label_rows(labels: &[Category], query: &str) -> Vec<LabelRow> {
    let query = query.trim();
    let names: Vec<&str> = labels.iter().map(|label| label.name.as_str()).collect();
    nest(&names)
        .into_iter()
        .filter(|row| query.is_empty() || found(names[row.index], query).is_some())
        .map(|row| {
            let label = &labels[row.index];
            let whole = names[row.index].to_owned();
            LabelRow {
                id: Some(label.id),
                depth: if query.is_empty() {
                    i32::try_from(row.depth).unwrap_or(i32::MAX)
                } else {
                    0
                },
                colour: category_colour_id(label.colour),
                shown: label.shown,
                marks: marks(&whole, query),
                name: if query.is_empty() {
                    row.name
                } else {
                    whole.clone()
                },
                spoken_name: whole,
            }
        })
        .collect()
}

/// What stands in place of the rows when nothing fits.
pub(crate) fn none_text(rows: &[LabelRow], query: &str) -> String {
    let query = query.trim();
    if rows.is_empty() && !query.is_empty() {
        format!("No label matches “{query}”.")
    } else {
        String::new()
    }
}

pub(crate) fn label_values(rows: &[LabelRow]) -> QVariant {
    list(rows.iter().map(|row| {
        object([
            ("name", text(&row.name)),
            ("depth", QVariant::from(&row.depth)),
            ("label", QVariant::from(&row.id.is_some())),
            ("colour", text(row.colour)),
            ("shown", QVariant::from(&row.shown)),
            ("marks", text(&row.marks)),
            ("spokenName", text(&row.spoken_name)),
        ])
    }))
}

#[cfg(test)]
mod tests {
    use super::super::mail_data::tests::label;
    use super::*;

    fn rows(query: &str) -> Vec<(String, i32, String, bool)> {
        let labels = [
            label(1, "Travel/Norway", false),
            label(2, "Receipts", true),
            label(3, "Travel", true),
        ];
        label_rows(&labels, query)
            .into_iter()
            .map(|row| (row.name, row.depth, row.spoken_name, row.shown))
            .collect()
    }

    fn row(name: &str, depth: i32, whole: &str, shown: bool) -> (String, i32, String, bool) {
        (name.to_owned(), depth, whole.to_owned(), shown)
    }

    #[test]
    fn labels_are_a_tree_until_something_is_typed() {
        assert_eq!(
            rows(" "),
            [
                row("Receipts", 0, "Receipts", true),
                row("Travel", 0, "Travel", true),
                row("Norway", 1, "Travel/Norway", false),
            ]
        );
        assert_eq!(
            rows("nor"),
            [row("Travel/Norway", 0, "Travel/Norway", false)]
        );
        assert_eq!(rows("xyz"), []);
    }

    #[test]
    fn nothing_found_is_said() {
        let labels = [label(1, "Travel", true)];
        let said = |query| none_text(&label_rows(&labels, query), query);
        assert_eq!(said("xyz "), "No label matches “xyz”.");
        assert_eq!(said("tra"), "");
        assert_eq!(none_text(&[], ""), "");
    }
}
