//! What the contacts' objects give QML as lists and maps of parts: actions, bars, menus, fields, drop-downs.

use cxx_qt_lib::QVariant;

use super::contact_details_view::{Field, Past};
use super::contact_form_view::{Chip, Choice, Postal, Shown, Typed};
use super::contact_twins_view::Side;
use super::contacts_text::{Action, Bar, MenuLine};
use super::contacts_view::Sort;
use super::person_card_view::CardRow;
use super::values::{ToQt, list, object, text};

/// A part as an object of JavaScript.
trait Part {
    fn part(&self) -> QVariant;
}

macro_rules! parts {
    ($($type:ty),+ $(,)?) => {$(
        impl ToQt for Vec<$type> {
            type Qt = QVariant;

            fn to_qt(&self) -> QVariant {
                list(self.iter().map(Part::part))
            }
        }
    )+};
}

parts!(
    Action, Bar, MenuLine, Field, Past, Choice, Postal, Typed, Sort, CardRow, Chip
);

impl Part for Action {
    fn part(&self) -> QVariant {
        object([
            ("id", text(self.id)),
            ("text", text(&self.text)),
            ("icon", text(self.icon)),
            ("kind", text(self.kind)),
        ])
    }
}

impl Part for Bar {
    fn part(&self) -> QVariant {
        object([
            ("id", text(&self.id)),
            ("icon", text(self.icon)),
            ("title", text(self.title)),
            ("text", text(&self.text)),
            ("actions", self.actions.to_qt()),
        ])
    }
}

impl ToQt for Shown {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|id| text(id)))
    }
}

/// A single bar: an empty map for none.
impl ToQt for Bar {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        if self.id.is_empty() {
            object([])
        } else {
            self.part()
        }
    }
}

impl Part for MenuLine {
    fn part(&self) -> QVariant {
        object([
            ("command", text(self.command)),
            ("text", text(&self.text)),
            ("keys", text(self.keys)),
            ("icon", text("")),
            ("destructive", QVariant::from(&self.destructive)),
            ("group", text(self.group)),
            ("available", QVariant::from(&self.available)),
        ])
    }
}

impl Part for Field {
    fn part(&self) -> QVariant {
        object([
            ("id", text(&self.id)),
            ("label", text(self.label)),
            ("value", text(&self.value)),
            ("note", text(&self.note)),
            ("action", text(self.action)),
            ("actionText", text(self.action_text)),
            ("copies", QVariant::from(&self.copies)),
            ("multiline", QVariant::from(&self.multiline)),
            ("spoken", text(&self.spoken)),
        ])
    }
}

impl Part for Past {
    fn part(&self) -> QVariant {
        object([
            ("kind", text(self.kind)),
            ("icon", text(self.icon)),
            ("title", text(&self.title)),
            ("time", text(&self.time)),
            ("spoken", text(&self.spoken)),
        ])
    }
}

impl Part for Choice {
    fn part(&self) -> QVariant {
        object([
            ("id", text(&self.id)),
            ("text", text(&self.text)),
            ("chosen", QVariant::from(&self.chosen)),
        ])
    }
}

impl Part for Typed {
    fn part(&self) -> QVariant {
        object([
            ("id", text(&self.id)),
            ("value", text(&self.value)),
            ("kinds", self.kinds.to_qt()),
            ("problem", text(&self.problem)),
            ("locked", QVariant::from(&self.locked)),
        ])
    }
}

impl Part for Postal {
    fn part(&self) -> QVariant {
        let part = |(id, label, value): &(&str, &str, String)| {
            object([
                ("id", text(id)),
                ("label", text(label)),
                ("value", text(value)),
            ])
        };
        object([
            ("id", text(&self.id)),
            ("parts", list(self.parts.iter().map(part))),
            ("kinds", self.kinds.to_qt()),
        ])
    }
}

impl Part for Sort {
    fn part(&self) -> QVariant {
        object([
            ("id", text(self.id)),
            ("text", text(self.text)),
            ("chosen", QVariant::from(&self.chosen)),
        ])
    }
}

impl Part for CardRow {
    fn part(&self) -> QVariant {
        object([("icon", text(self.icon)), ("text", text(&self.text))])
    }
}

impl Part for Chip {
    fn part(&self) -> QVariant {
        object([("id", text(self.id)), ("text", text(self.text))])
    }
}

impl ToQt for Side {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        object([
            ("initials", text(&self.initials)),
            ("name", text(&self.name)),
            ("place", text(&self.place)),
            ("lines", list(self.lines.iter().map(|line| text(line)))),
        ])
    }
}
