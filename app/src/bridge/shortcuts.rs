//! `Shortcuts`: the QML singleton of the shortcut sheet (ARCHITECTURE §9.6, DESIGN §3.14). What it
//! lists is worked out in `shortcuts_view.rs`.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::commands::{CommandId, command};

use super::acting;
use super::shortcuts_view::{Line, Section, Sheet, sheet};
use super::values::{list, object, text};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QVariant, groups, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(QString, count_text, READ, NOTIFY)]
        #[qproperty(QString, palette_keys, READ, CONSTANT)]
        type Shortcuts = super::ShortcutsRust;

        /// Lists the shortcuts that fit what is typed; all for nothing. In the window of a message, those
        /// that work there.
        #[qinvokable]
        fn search(self: Pin<&mut Shortcuts>, text: &QString);
    }
}

/// The Rust side of `Shortcuts`.
pub struct ShortcutsRust {
    groups: QVariant,
    empty_text: QString,
    count_text: QString,
    palette_keys: QString,
    sheet: Sheet,
}

impl Default for ShortcutsRust {
    fn default() -> Self {
        let all = sheet("", false, None);
        let keys = command(CommandId::CommandPalette).shown_keys();
        Self {
            groups: groups(&all),
            empty_text: QString::default(),
            count_text: QString::default(),
            palette_keys: QString::from(keys),
            sheet: all,
        }
    }
}

fn groups(sheet: &Sheet) -> QVariant {
    list(sheet.sections.iter().map(section))
}

fn section(section: &Section) -> QVariant {
    object([
        ("title", text(section.title)),
        ("column", QVariant::from(&section.column)),
        ("rows", list(section.lines.iter().map(line))),
    ])
}

fn line(line: &Line) -> QVariant {
    object([
        ("name", text(line.name)),
        ("keys", text(line.keys)),
        ("marks", text(&line.marks)),
        ("note", text(&line.note)),
    ])
}

impl qobject::Shortcuts {
    fn search(mut self: Pin<&mut Self>, text: &QString) {
        let (in_window, place) = acting::with(|acting| (acting.in_window, acting.key_place()));
        let next = sheet(&text.to_string(), in_window, place);
        let before = std::mem::replace(&mut self.as_mut().rust_mut().sheet, next.clone());
        if before.sections != next.sections {
            self.as_mut().rust_mut().groups = groups(&next);
            self.as_mut().groups_changed();
        }
        if before.empty_text != next.empty_text {
            self.as_mut().rust_mut().empty_text = QString::from(&next.empty_text);
            self.as_mut().empty_text_changed();
        }
        if before.count_text != next.count_text {
            self.as_mut().rust_mut().count_text = QString::from(&next.count_text);
            self.count_text_changed();
        }
    }
}
