//! `Settings`: the QML singleton for the Settings dialog's sections (ARCHITECTURE §9.2,
//! DESIGN §3.9). It lists only the sections that are built; the dialog reopens at the one last
//! shown.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QStringList};

/// The sections that are built, in order (DESIGN §3.9; the others come as they are drawn and
/// built, §3.11).
pub(crate) const SECTIONS: &[&str] = &["Accounts"];

/// The section `index` names, when it is one.
pub(crate) fn section_at(index: i32) -> Option<i32> {
    usize::try_from(index)
        .ok()
        .filter(|&index| index < SECTIONS.len())
        .map(|_| index)
}

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QStringList, sections, READ, CONSTANT)]
        #[qproperty(i32, section, READ, NOTIFY)]
        type Settings = super::SettingsRust;

        /// Shows the section at `index`; out of range does nothing.
        #[qinvokable]
        fn show_section(self: Pin<&mut Settings>, index: i32);
    }
}

/// The Rust side of `Settings`.
pub struct SettingsRust {
    sections: QStringList,
    section: i32,
}

impl Default for SettingsRust {
    fn default() -> Self {
        let mut sections = QStringList::default();
        for &title in SECTIONS {
            sections.append(QString::from(title));
        }
        Self {
            sections,
            section: 0,
        }
    }
}

impl qobject::Settings {
    fn show_section(mut self: Pin<&mut Self>, index: i32) {
        if let Some(index) = section_at(index)
            && self.section != index
        {
            self.as_mut().rust_mut().section = index;
            self.section_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_built_sections_are_offered() {
        assert_eq!(SECTIONS, ["Accounts"]);
        assert_eq!(section_at(0), Some(0));
        for outside in [-1, 1, 6, i32::MAX, i32::MIN] {
            assert_eq!(section_at(outside), None, "{outside}");
        }
    }
}
