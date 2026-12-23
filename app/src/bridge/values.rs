//! JavaScript values for QML: lists of objects, for what is shown whole and is never long (a menu's
//! lines, the days of a month). Anything longer is a list model.

use cxx_qt::QObject;
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QList, QMap, QMapPair_QString_QVariant,
    QObjectMutPtr, QString, QStringList, QVariant,
};

/// A text value.
pub(crate) fn text(text: &str) -> QVariant {
    QVariant::from(&QString::from(text))
}

/// An object with these properties.
pub(crate) fn object<const N: usize>(properties: [(&str, QVariant); N]) -> QVariant {
    let mut map = QMap::<QMapPair_QString_QVariant>::default();
    for (name, value) in properties {
        map.insert(QString::from(name), value);
    }
    QVariant::from(&map)
}

/// An array.
pub(crate) fn list(values: impl IntoIterator<Item = QVariant>) -> QVariant {
    let mut list = QList::<QVariant>::default();
    for value in values {
        list.append(value);
    }
    QVariant::from(&list)
}

/// A value of a view's plain Rust as the property that shows it.
pub(crate) trait ToQt {
    type Qt;

    fn to_qt(&self) -> Self::Qt;
}

macro_rules! as_it_is {
    ($($kind:ty),+) => {$(
        impl ToQt for $kind {
            type Qt = Self;

            fn to_qt(&self) -> Self {
                *self
            }
        }
    )+};
}

as_it_is!(bool, i32, f64);

impl ToQt for &'static str {
    type Qt = QString;

    fn to_qt(&self) -> QString {
        QString::from(*self)
    }
}

impl ToQt for String {
    type Qt = QString;

    fn to_qt(&self) -> QString {
        QString::from(self)
    }
}

impl<T: AsRef<str>> ToQt for Vec<T> {
    type Qt = QStringList;

    fn to_qt(&self) -> QStringList {
        let mut list = QStringList::default();
        for one in self {
            list.append(QString::from(one.as_ref()));
        }
        list
    }
}

/// Switches, one for each entry of another list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Switches(pub(crate) Vec<bool>);

impl ToQt for Switches {
    type Qt = QList<bool>;

    fn to_qt(&self) -> QList<bool> {
        let mut list = QList::<bool>::default();
        for on in &self.0 {
            list.append(*on);
        }
        list
    }
}

/// Places in another list, one for each entry of a third; -1 for none.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Indexes(pub(crate) Vec<i32>);

impl ToQt for Indexes {
    type Qt = QList<i32>;

    fn to_qt(&self) -> QList<i32> {
        let mut list = QList::<i32>::default();
        for index in &self.0 {
            list.append(*index);
        }
        list
    }
}

/// Whether a property is to be told of again: exactly, for fractions too, since the least step counts.
pub(crate) fn is_another<T: PartialEq>(shown: &T, next: &T) -> bool {
    shown != next
}

/// Takes `next` as the object's `face`: every property that differs gets its value, and only then are
/// those told of, so nobody sees half of a change.
macro_rules! show_face {
    ($object:expr, $next:expr, { $($field:ident => $changed:ident),+ $(,)? }) => {{
        let next = $next;
        let mut told = Vec::<fn(core::pin::Pin<&mut Self>)>::new();
        $(
            if $crate::bridge::values::is_another(&$object.face.$field, &next.$field) {
                let value = $crate::bridge::values::ToQt::to_qt(&next.$field);
                $object.as_mut().rust_mut().$field = value;
                told.push(|object| object.$changed());
            }
        )+
        $object.as_mut().rust_mut().face = next;
        for tell in told {
            tell($object.as_mut());
        }
    }};
}
pub(crate) use show_face;

/// An object that belongs to another one, as the value of a property of that.
///
/// # Safety
///
/// `object` is an object of the bridge, whose first base is `QObject` or a class that has it first; it
/// lives as long as the one that has the property.
pub(crate) unsafe fn part<T>(object: &T) -> QVariant {
    let object = std::ptr::from_ref(object).cast_mut().cast::<QObject>();
    // SAFETY: the first base is at the same address, says the caller.
    QVariant::from(&unsafe { QObjectMutPtr::from_raw(object) })
}

/// How `old` becomes `new`: from which row on, how many go and how many come in their place.
pub(crate) fn changed_rows<T: PartialEq>(old: &[T], new: &[T]) -> (usize, usize, usize) {
    let same = |(one, other): &(&T, &T)| one == other;
    let head = old.iter().zip(new).take_while(same).count();
    let (old, new) = (&old[head..], &new[head..]);
    let tail = old.iter().rev().zip(new.iter().rev());
    let tail = tail.take_while(same).count();
    (head, old.len() - tail, new.len() - tail)
}

/// What a list model of rows does beside its own calls: `show_rows` and Qt's three. The object has
/// `rows`, a `Vec` of what `$cell` makes a role's value of; `$roles` are their names.
macro_rules! list_model {
    ($object:ty, $row:ty, $roles:expr, $cell:expr) => {
        impl $object {
            /// Shows `next`: the rows between those that stay come and go.
            fn show_rows(mut self: core::pin::Pin<&mut Self>, next: Vec<$row>) {
                let (at, gone, come) = $crate::bridge::values::changed_rows(&self.rows, &next);
                let root = cxx_qt_lib::QModelIndex::default();
                let place = |row: usize| i32::try_from(row).unwrap_or(i32::MAX);
                // The rows that change where they are.
                let same = if gone == come { gone } else { 0 };
                if same > 0 {
                    self.as_mut().rust_mut().rows = next;
                    let first = self.index(place(at), 0, &root);
                    let last = self.index(place(at + same - 1), 0, &root);
                    self.data_changed(&first, &last, &cxx_qt_lib::QVector::default());
                    return;
                }
                if gone > 0 {
                    // SAFETY: the range is not empty, and exactly those rows go between the calls.
                    unsafe {
                        self.as_mut()
                            .begin_remove_rows(&root, place(at), place(at + gone - 1));
                        self.as_mut().rust_mut().rows.drain(at..at + gone);
                        self.as_mut().end_remove_rows();
                    }
                }
                if come > 0 {
                    // SAFETY: the same, for the rows that come.
                    unsafe {
                        self.as_mut()
                            .begin_insert_rows(&root, place(at), place(at + come - 1));
                        self.as_mut().rust_mut().rows = next;
                        self.end_insert_rows();
                    }
                }
            }

            fn data(&self, index: &cxx_qt_lib::QModelIndex, role: i32) -> cxx_qt_lib::QVariant {
                let row = usize::try_from(index.row()).ok();
                let row = row.and_then(|row| self.rows.get(row));
                let role = usize::try_from(role - $crate::bridge::values::FIRST_ROLE).ok();
                let role = role.and_then(|role| $roles.get(role).copied());
                match (row, role) {
                    (Some(row), Some(role)) => $cell(row, role),
                    _ => cxx_qt_lib::QVariant::default(),
                }
            }

            fn role_names(&self) -> cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray> {
                $crate::bridge::values::role_names(&$roles)
            }

            fn row_count(&self, parent: &cxx_qt_lib::QModelIndex) -> i32 {
                if parent.is_valid() {
                    0
                } else {
                    i32::try_from(self.rows.len()).unwrap_or(i32::MAX)
                }
            }
        }
    };
}
pub(crate) use list_model;

/// The number of a model's first role (`Qt::UserRole`).
pub(crate) const FIRST_ROLE: i32 = 256;

pub(crate) fn role_names(roles: &[&str]) -> QHash<QHashPair_i32_QByteArray> {
    let mut names = QHash::<QHashPair_i32_QByteArray>::default();
    for (number, name) in (FIRST_ROLE..).zip(roles) {
        names.insert(number, QByteArray::from(*name));
    }
    names
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::changed_rows;

    #[test]
    fn only_what_differs_changes() {
        assert_eq!(changed_rows::<i32>(&[], &[]), (0, 0, 0));
        assert_eq!(changed_rows(&[1, 2, 3], &[1, 2, 3]), (3, 0, 0));
        assert_eq!(changed_rows(&[1, 2, 3], &[1, 3]), (1, 1, 0));
        assert_eq!(changed_rows(&[1, 3], &[1, 2, 3]), (1, 0, 1));
        assert_eq!(changed_rows(&[1, 2, 3], &[1, 5, 3]), (1, 1, 1));
        // The same row twice is not counted from both ends.
        assert_eq!(changed_rows(&[1, 1], &[1]), (1, 1, 0));
        assert_eq!(changed_rows(&[1], &[1, 1]), (1, 0, 1));
    }

    proptest! {
        #[test]
        fn the_change_makes_the_new_rows(
            old in proptest::collection::vec(0..4, 0..8),
            new in proptest::collection::vec(0..4, 0..8),
        ) {
            let (at, gone, come) = changed_rows(&old, &new);
            let mut rows = old;
            rows.splice(at..at + gone, new[at..at + come].iter().copied());
            prop_assert_eq!(rows, new);
        }
    }
}
