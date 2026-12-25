//! The parts of a message a user can change, their values, and how those are written in the
//! database.

use my_mail_model::{CategoryName, Classification, Day, FlagDates, FlagStatus, Marks, Places};
use serde::{Deserialize, Serialize};

use super::labels::Labels;
use crate::StoreError;
use crate::db::Db;
use crate::messages::{
    classification_from_column, classification_to_column, flag_from_column, flag_to_column,
};

/// A part of a message that is changed, sent, refused and taken back by itself. The numbers are the
/// `field` columns'.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub(crate) enum Field {
    Read = 0,
    Flag = 1,
    Focus = 2,
    Categories = 3,
    Place = 4,
    /// When it comes back and where it stands; kept here only, never sent.
    Snooze = 5,
    /// Deleted for good; only in `step_changes`, for the count of what failed.
    Gone = 6,
}

impl Field {
    pub(crate) fn column(self) -> i64 {
        i64::from(self as u8)
    }
}

/// A follow-up flag with its days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct Flag {
    /// As in the `flag` column.
    pub(crate) status: i64,
    pub(crate) start: Option<i64>,
    pub(crate) due: Option<i64>,
}

impl Flag {
    pub(crate) fn new(status: FlagStatus, dates: Option<FlagDates>) -> Self {
        // Only a flag that is up has days: the server drops them with it.
        let dates = dates.filter(|_| status == FlagStatus::Flagged);
        Self {
            status: flag_to_column(status),
            start: dates.map(|dates| i64::from(dates.start.epoch_days())),
            due: dates.map(|dates| i64::from(dates.due.epoch_days())),
        }
    }

    pub(crate) fn status(self) -> Option<FlagStatus> {
        flag_from_column(self.status)
    }

    pub(crate) fn dates(self) -> Option<FlagDates> {
        Some(FlagDates {
            start: Day::from_epoch_days(self.start?)?,
            due: Day::from_epoch_days(self.due?)?,
        })
    }
}

/// Categories given and taken, by name. A name is in one of the two at most.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub(crate) struct Delta {
    pub(crate) add: Vec<String>,
    pub(crate) remove: Vec<String>,
}

fn same(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

fn has(names: &[String], name: &str) -> bool {
    names.iter().any(|one| same(one, name))
}

impl Delta {
    pub(crate) fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }

    /// What is left of it to do to `names`.
    pub(crate) fn against(&self, names: &[String]) -> Self {
        let mut left = Self::default();
        for name in &self.add {
            if !has(names, name) && !has(&left.add, name) {
                left.add.push(name.clone());
            }
        }
        for name in &self.remove {
            // Taken away as it is written there.
            for there in names.iter().filter(|there| same(there, name)) {
                if !has(&left.remove, there) && !has(&left.add, there) {
                    left.remove.push(there.clone());
                }
            }
        }
        left
    }

    /// `names` with it done.
    pub(crate) fn applied_to(&self, names: &[String]) -> Vec<String> {
        let mut result: Vec<String> = names
            .iter()
            .filter(|name| !has(&self.remove, name))
            .cloned()
            .collect();
        for name in &self.add {
            if !has(&result, name) {
                result.push(name.clone());
            }
        }
        result
    }

    /// First this one, then `later`.
    pub(crate) fn then(&self, later: &Self) -> Self {
        let without = |names: &[String], but: &[String]| -> Vec<String> {
            names
                .iter()
                .filter(|name| !has(but, name))
                .cloned()
                .collect()
        };
        let mut merged = Self {
            add: without(&self.add, &later.remove),
            remove: without(&self.remove, &later.add),
        };
        for (into, from) in [
            (&mut merged.add, &later.add),
            (&mut merged.remove, &later.remove),
        ] {
            for name in from {
                if !has(into, name) {
                    into.push(name.clone());
                }
            }
        }
        merged
    }

    /// What is left of it after `later` was done: no category it gives or takes that `later` took or gave.
    pub(crate) fn overruled_by(&self, later: &Self) -> Self {
        let without = |names: &[String], but: &[String]| -> Vec<String> {
            names
                .iter()
                .filter(|name| !has(but, name))
                .cloned()
                .collect()
        };
        Self {
            add: without(&self.add, &later.remove),
            remove: without(&self.remove, &later.add),
        }
    }

    pub(crate) fn undone(&self) -> Self {
        Self {
            add: self.remove.clone(),
            remove: self.add.clone(),
        }
    }
}

/// A field's value: what it was, what it is to be, or for categories what changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Value {
    Read(bool),
    Flag(Flag),
    /// As in the `classification` column.
    Focus(i64),
    Categories(Delta),
    Place {
        /// Our id of the folder; `None` when the server has it in one not known here.
        folder: Option<i64>,
        /// The [places](Places::bits) it goes back into, where the folder that shows them doesn't say all of them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        places: Option<u8>,
    },
    Snooze {
        until: Option<i64>,
        /// Where it stands in a list by date, when not where it was received.
        stands: Option<i64>,
    },
    Gone,
}

impl Value {
    pub(crate) fn field(&self) -> Field {
        match self {
            Self::Read(_) => Field::Read,
            Self::Flag(_) => Field::Flag,
            Self::Focus(_) => Field::Focus,
            Self::Categories(_) => Field::Categories,
            Self::Place { .. } => Field::Place,
            Self::Snooze { .. } => Field::Snooze,
            Self::Gone => Field::Gone,
        }
    }

    pub(crate) fn focus(classification: Classification) -> Self {
        Self::Focus(classification_to_column(classification))
    }

    pub(crate) fn classification(value: i64) -> Option<Classification> {
        classification_from_column(value)
    }

    /// Moved there.
    pub(crate) fn place(folder: i64) -> Self {
        Self::Place {
            folder: Some(folder),
            places: None,
        }
    }

    pub(crate) fn write(&self) -> String {
        // Plain data with text keys: it always has a JSON form.
        serde_json::to_string(self).unwrap_or_default()
    }

    pub(crate) fn read(
        db: Db<'_>,
        table: &'static str,
        column: &'static str,
        text: &str,
    ) -> Result<Self, StoreError> {
        serde_json::from_str(text).map_err(|_| db.invalid(table, column))
    }
}

/// The parts of a message a user can change, as one side (the server, or what is shown) has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct State {
    /// `None`: it left the folder it was in, and nobody has said where it is now.
    pub(crate) folder: Option<i64>,
    /// Its places in a mailbox that has labels; `folder` is the one that shows them.
    pub(crate) labels: Option<Labels>,
    pub(crate) read: bool,
    pub(crate) flag: Flag,
    pub(crate) focus: i64,
    pub(crate) categories: Vec<String>,
}

impl State {
    /// Sets `value`'s field.
    pub(crate) fn set(&mut self, value: &Value) {
        match value {
            Value::Read(read) => self.read = *read,
            Value::Flag(flag) => self.flag = *flag,
            Value::Focus(focus) => self.focus = *focus,
            Value::Categories(delta) => self.categories = delta.applied_to(&self.categories),
            Value::Place { folder, places } => {
                self.folder = *folder;
                if let (Some(labels), Some(folder)) = (self.labels, folder)
                    && let Some(moved) = labels.placed(*folder, *places)
                {
                    self.folder = moved.folder().or(Some(*folder));
                    self.labels = Some(moved);
                }
            }
            Value::Snooze { .. } | Value::Gone => {}
        }
    }

    /// Whether `value` is so already.
    pub(crate) fn has(&self, value: &Value) -> bool {
        match value {
            Value::Read(read) => self.read == *read,
            Value::Flag(flag) => self.flag == *flag,
            Value::Focus(focus) => self.focus == *focus,
            Value::Categories(delta) => delta.against(&self.categories).is_empty(),
            Value::Place { folder, places } => {
                let moved = self
                    .labels
                    .and_then(|labels| Some((labels, labels.placed((*folder)?, *places)?)));
                match moved {
                    Some((labels, moved)) => self.folder.is_some() && labels == moved,
                    None => self.folder == *folder,
                }
            }
            Value::Snooze { .. } | Value::Gone => false,
        }
    }

    /// Its marks in a mailbox that has labels; `None` when where it is there is not known, or it is in a mailbox that has none.
    pub(crate) fn marks(&self) -> Option<Marks> {
        Some(Marks {
            places: self.labels?.places,
            unread: !self.read,
            flagged: self.flag.status() == Some(FlagStatus::Flagged),
            categories: self
                .categories
                .iter()
                .filter_map(|name| CategoryName::new(name))
                .collect(),
        })
    }

    /// Gives it `marks`, in a mailbox that has labels.
    pub(crate) fn mark(&mut self, marks: &Marks) {
        self.read = !marks.unread;
        if marks.flagged != (self.flag.status() == Some(FlagStatus::Flagged)) {
            let status = if marks.flagged {
                FlagStatus::Flagged
            } else {
                FlagStatus::NotFlagged
            };
            self.flag = Flag::new(status, None);
        }
        self.categories = marks
            .categories
            .iter()
            .map(|name| name.as_str().to_owned())
            .collect();
        if let Some(labels) = &mut self.labels {
            labels.places = marks.places;
            self.folder = labels.folder().or(self.folder);
        }
    }

    /// Whether the message can be moved into `folder`.
    pub(crate) fn can_be_in(&self, folder: i64) -> bool {
        self.labels.is_none_or(|labels| labels.can_be_in(folder))
    }

    /// Has the message where `other` has it.
    pub(crate) fn place_as(&mut self, other: &Self) {
        self.folder = other.folder;
        self.labels = other.labels;
    }

    /// What brings it back to where it is now, after it was `moved`.
    pub(crate) fn way_back(&self, moved: &Self) -> Value {
        let places = match (self.labels, moved.labels) {
            (Some(now), Some(then)) => Some(now.places)
                .filter(|places| places.are_lost_by(then.places))
                .map(Places::bits),
            _ => None,
        };
        Value::Place {
            folder: self.folder,
            places,
        }
    }

    /// The value `field` has. For categories, nothing: they change by name.
    pub(crate) fn get(&self, field: Field) -> Value {
        match field {
            Field::Read => Value::Read(self.read),
            Field::Flag => Value::Flag(self.flag),
            Field::Focus => Value::Focus(self.focus),
            Field::Place => Value::Place {
                folder: self.folder,
                places: None,
            },
            Field::Categories => Value::Categories(Delta::default()),
            Field::Snooze => Value::Snooze {
                until: None,
                stands: None,
            },
            Field::Gone => Value::Gone,
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn names(all: &[&str]) -> Vec<String> {
        all.iter().map(|&name| name.to_owned()).collect()
    }

    fn sorted(mut names: Vec<String>) -> Vec<String> {
        for name in &mut names {
            *name = name.to_lowercase();
        }
        names.sort();
        names
    }

    #[test]
    fn categories_change_by_name_whatever_the_case() {
        let delta = Delta {
            add: names(&["Travel", "travel", "Finance"]),
            remove: names(&["URGENT"]),
        };
        let there = names(&["finance", "Urgent", "Home"]);
        let left = delta.against(&there);
        assert_eq!(left.add, names(&["Travel"]));
        assert_eq!(left.remove, names(&["Urgent"]), "as it is written there");
        assert_eq!(
            left.applied_to(&there),
            names(&["finance", "Home", "Travel"])
        );
        assert_eq!(left.undone().applied_to(&left.applied_to(&there)).len(), 3);
        assert!(delta.against(&delta.applied_to(&there)).is_empty());
    }

    #[test]
    fn values_come_back_as_they_were_written() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        let db = Db::new(&connection, std::path::Path::new("/x"));
        for value in [
            Value::Read(true),
            Value::Flag(Flag {
                status: 1,
                start: Some(-3),
                due: Some(5),
            }),
            Value::Focus(1),
            Value::Categories(Delta {
                add: names(&["a\"b", "ü"]),
                remove: names(&["c"]),
            }),
            Value::Place {
                folder: None,
                places: None,
            },
            Value::Place {
                folder: Some(3),
                places: Some(5),
            },
            Value::Snooze {
                until: Some(1),
                stands: None,
            },
            Value::Gone,
        ] {
            assert_eq!(Value::read(db, "t", "c", &value.write()).unwrap(), value);
        }
        assert!(matches!(
            Value::read(db, "t", "c", "nonsense"),
            Err(StoreError::InvalidRow {
                table: "t",
                column: "c",
                ..
            })
        ));
    }

    proptest! {
        #[test]
        fn one_after_the_other_is_both_together(
            there in proptest::collection::vec("[a-dA-D]", 0..4),
            changes in proptest::collection::vec(
                (proptest::collection::vec("[a-dA-D]", 0..3), proptest::collection::vec("[e-hE-H]", 0..3), any::<bool>()),
                2,
            ),
        ) {
            let delta = |(one, two, turned): (Vec<String>, Vec<String>, bool)| {
                if turned { Delta { add: two, remove: one } } else { Delta { add: one, remove: two } }
            };
            let mut deltas = changes.into_iter().map(delta);
            let (first, second) = (deltas.next().unwrap(), deltas.next().unwrap());
            let apart = second.applied_to(&first.applied_to(&there));
            let together = first.then(&second).applied_to(&there);
            // The spelling of a name may differ when both have it; the set of names does not.
            let set = |names: Vec<String>| { let mut names = sorted(names); names.dedup(); names };
            prop_assert_eq!(set(apart), set(together));
        }
    }
}
