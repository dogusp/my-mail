//! `Settings`: the QML singleton for the Settings dialog's sections (ARCHITECTURE §9.2,
//! DESIGN §3.9). The dialog reopens at the one last shown.

use core::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QStringList};
use my_mail_core::palette::SettingPlace;

/// The sections, in order (DESIGN §3.9).
pub(crate) const SECTIONS: &[&str] = &[
    "Accounts",
    "Appearance",
    "Mail",
    "Rules",
    "Calendar",
    "Writing",
    "Encryption",
    "Automatic replies",
    "Notifications",
    "Import and export",
    "Keyboard",
    "About",
];

/// The setting that no Linux desktop has (DESIGN §3.17).
const ICON_NUMBER: &str = "icon-number";

/// The settings the palette finds: their section, their id there (the `settingId` of the row in the
/// view), what they are, and other words for them.
const PLACES: &[(&str, &str, &str, &[&str])] = &[
    (
        "Appearance",
        "accent",
        "accent colour",
        &["color", "highlight"],
    ),
    (
        "Appearance",
        "dark-messages",
        "darken messages",
        &["white", "newsletter", "original colours"],
    ),
    (
        "Appearance",
        "density",
        "density",
        &["compact", "comfortable", "rows"],
    ),
    (
        "Appearance",
        "text-size",
        "text size",
        &["font", "larger", "smaller", "zoom"],
    ),
    ("Appearance", "motion", "motion", &["animation", "reduced"]),
    (
        "Appearance",
        "title-bar",
        "the desktop's title bar",
        &["window", "decorations"],
    ),
    (
        "Mail",
        "conversations",
        "show as conversations",
        &["threads", "group"],
    ),
    (
        "Mail",
        "previews",
        "show previews",
        &["snippet", "first line"],
    ),
    ("Mail", "mark-read", "mark as read", &["unread", "seen"]),
    (
        "Mail",
        "after-move",
        "after archiving, deleting or moving",
        &["next message"],
    ),
    ("Mail", "focused", "Focused and Other", &["inbox", "tabs"]),
    (
        "Mail",
        "senders",
        "pictures: allowed senders",
        &["images", "remote"],
    ),
    (
        "Mail",
        "keep",
        "keep text and files for",
        &["offline", "download"],
    ),
    (
        "Mail",
        "space",
        "space used",
        &["disk", "storage", "free up"],
    ),
    (
        "Mail",
        "mail-links",
        "links to mail addresses",
        &["mailto", "default"],
    ),
    (
        "Calendar",
        "week-start",
        "week starts on",
        &["first day", "monday", "sunday"],
    ),
    (
        "Calendar",
        "working-days",
        "working days",
        &["work week", "weekend"],
    ),
    (
        "Calendar",
        "working-hours",
        "working hours",
        &["office hours", "work time"],
    ),
    ("Calendar", "week-numbers", "week numbers", &["weeks"]),
    (
        "Calendar",
        "second-zone",
        "second time zone",
        &["timezone", "clock"],
    ),
    (
        "Calendar",
        "new-events",
        "new events go to",
        &["default calendar"],
    ),
    (
        "Calendar",
        "reminder",
        "remind me of new events",
        &["reminders", "alarm"],
    ),
    (
        "Calendar",
        "online",
        "online meeting",
        &["teams", "meet", "video"],
    ),
    (
        "Notifications",
        "next-meeting",
        "show the next meeting",
        &["calendar", "card"],
    ),
    (
        "Notifications",
        "reminders",
        "show reminders",
        &["calendar", "alarm", "snooze"],
    ),
    (
        "Notifications",
        ICON_NUMBER,
        "number of unread mail on the icon",
        &["badge", "taskbar", "dock"],
    ),
    (
        "Import and export",
        "bring-in",
        "bring in mail",
        &["pst", "mbox", "eml", "outlook", "thunderbird", "takeout"],
    ),
    (
        "Import and export",
        "save-mail",
        "save mail, calendars and contacts as files",
        &["export", "backup", "mbox", "eml", "ics", "vcf", "archive"],
    ),
    ("About", "licences", "licences", &["license", "open source"]),
    ("About", "report", "report a problem", &["bug", "issue"]),
];

/// The sections and the settings as the palette finds them: "Settings: Accounts", "Settings: accent
/// colour".
pub(crate) fn places() -> Vec<SettingPlace> {
    let words = |section: &str| -> &[&str] {
        match section {
            "Accounts" => &["sign in", "remove", "mailbox"],
            "Appearance" => &["theme", "dark", "light", "look"],
            "Mail" => &["reading", "list", "offline"],
            "Rules" => &["filter", "sort", "automatic", "move new mail"],
            "Calendar" => &["events", "week", "time zone"],
            "Writing" => &[
                "signature",
                "undo send",
                "compose",
                "spelling",
                "dictionary",
            ],
            "Encryption" => &[
                "key",
                "certificate",
                "passphrase",
                "sign",
                "backup",
                "find encrypted mail",
            ],
            "Automatic replies" => &["out of office", "vacation", "away", "holiday"],
            "Notifications" => &["alerts", "sound", "new mail"],
            "Import and export" => &["old mail", "files", "backup"],
            "Keyboard" => &["shortcuts", "keys", "hotkeys"],
            "About" => &["version", "licence", "source"],
            _ => &[],
        }
    };
    let place = |id: String, name: &str, place: &str, words: &[&str]| SettingPlace {
        id,
        name: format!("Settings: {name}"),
        place: place.to_owned(),
        words: words.iter().map(|word| (*word).to_owned()).collect(),
    };
    let sections = SECTIONS.iter().map(|section| {
        let id = (*section).to_owned();
        place(id, section, "Settings", words(section))
    });
    let settings = PLACES
        .iter()
        .filter(|(_, id, ..)| *id != ICON_NUMBER || crate::system::name() != "linux")
        .map(|(section, id, name, words)| place(format!("{section}/{id}"), name, section, words));
    sections.chain(settings).collect()
}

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
            tracing::debug!(
                section = usize::try_from(index)
                    .ok()
                    .and_then(|index| SECTIONS.get(index)),
                "settings section shown"
            );
            self.as_mut().rust_mut().section = index;
            self.section_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_finds_every_section_and_every_setting() {
        let places = places();
        // The switch of the icon's number is only where the icon has one.
        let left_out = usize::from(crate::system::name() == "linux");
        assert_eq!(places.len(), SECTIONS.len() + PLACES.len() - left_out);
        assert_eq!(
            places
                .iter()
                .any(|place| place.id == format!("Notifications/{ICON_NUMBER}")),
            left_out == 0
        );
        assert_eq!(places[0].name, "Settings: Accounts");
        assert_eq!(places[0].id, SECTIONS[0]);
        assert!(places.iter().all(|place| !place.words.is_empty()));
        let accent = &places[SECTIONS.len()];
        assert_eq!(accent.name, "Settings: accent colour");
        assert_eq!(accent.place, "Appearance");
        assert_eq!(accent.id, "Appearance/accent");
        assert!(
            PLACES
                .iter()
                .all(|(section, ..)| SECTIONS.contains(section))
        );
    }

    /// A setting the palette leads to has a row to be marked, or its view finds it itself.
    #[test]
    fn every_setting_is_in_its_view() {
        let views = concat!(env!("CARGO_MANIFEST_DIR"), "/qml/Views/Settings");
        for (section, id, ..) in PLACES {
            let name = match *section {
                "Import and export" => "Files",
                name => name,
            };
            let view = std::fs::read_to_string(format!("{views}{name}.qml")).expect("the view");
            let rows = view.lines().filter(|line| {
                ["settingId:", "settingId !==", "settingId ==="]
                    .iter()
                    .any(|part| line.contains(part))
            });
            assert!(
                rows.into_iter()
                    .any(|line| line.contains(&format!("\"{id}\""))),
                "{section}/{id}"
            );
        }
    }

    #[test]
    fn only_the_sections_can_be_shown() {
        assert_eq!(section_at(0), Some(0));
        assert_eq!(section_at(7), Some(7));
        assert_eq!(section_at(11), Some(11));
        for outside in [-1, 12, i32::MAX, i32::MIN] {
            assert_eq!(section_at(outside), None, "{outside}");
        }
    }
}
