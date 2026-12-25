//! The list of shortcuts (`?`) has every key there is: each key of the commands, and each key the
//! interface handles itself, is in it or among the exceptions here, with the reason.

use std::collections::BTreeSet;
use std::path::Path;

use my_mail_core::commands::{COMMANDS, Keyboard, message_window_shortcuts_on, shortcuts_on};

/// Keys of commands that are not in the list.
const NOT_LISTED: &[(&str, &str)] = &[
    ("Ctrl+Shift+M", "the second key of New mail"),
    ("F3", "the second key of Search"),
    ("Ctrl+Shift+P", "the second key of the palette"),
    ("F5", "the second key of Sync now"),
    ("Ctrl+=", "Ctrl++ on keyboards where + needs Shift"),
    ("Ctrl+?", "the second key of the list itself"),
    ("F1", "the third key of the list itself"),
    ("Ctrl+Shift+Tab", "the way back of Ctrl+Tab"),
    ("Shift+F6", "the way back of F6"),
    ("Ctrl+0", "the board has one line for zooming"),
];

/// Where a key the interface handles itself is found.
enum Key {
    /// In the list, as this.
    Listed(&'static str),
    /// Not in the list.
    Own(&'static str),
}
use Key::{Listed, Own};

const WRITING: &str = "for writing: DESIGN §4.2 and the tooltips there";
const CALENDAR: &str = "while the calendar is shown: DESIGN §4.4";
const HERE: &str = "for what has the focus, as in every program";
const MENU: &str = "in the menu of its row";
const MAC: &str = "only on a Mac: DESIGN §4.7";
const TESTED: &str = "asked for only to leave the key alone";

/// The keys the QML files handle, but for the plain ones of [`EVERYWHERE`].
const HANDLED: &[(&str, &str, Key)] = &[
    ("AccountsPage", "Alt", Own(MENU)),
    ("AccountsPage", "Delete", Own(MENU)),
    ("AccountsPage", "F10", Listed("Shift+F10")),
    ("AccountsPage", "Menu", Listed("Shift+F10")),
    ("ActionsHost", "F10", Listed("F10")),
    ("CalendarPane", "Delete", Listed("Delete")),
    ("CalendarPane", "F10", Listed("Shift+F10")),
    ("CalendarPane", "F2", Listed("F2")),
    ("CalendarPane", "Menu", Listed("Shift+F10")),
    ("CalendarQuestionDialog", "Ctrl+Enter", Own(CALENDAR)),
    ("CalendarQuestionDialog", "Ctrl+Return", Own(CALENDAR)),
    ("CalendarQuick", "Ctrl", Own(CALENDAR)),
    ("CalendarQuick", "Q", Own(CALENDAR)),
    ("CalendarScreen", "1", Own(CALENDAR)),
    ("CalendarScreen", "5", Own(CALENDAR)),
    ("CalendarScreen", "Alt", Own(CALENDAR)),
    ("CalendarScreen", "Colon", Own(CALENDAR)),
    ("CalendarScreen", "Ctrl", Own(CALENDAR)),
    ("CalendarScreen", "Delete", Listed("Delete")),
    ("CalendarScreen", "Equal", Own(CALENDAR)),
    ("CalendarScreen", "F10", Listed("Shift+F10")),
    ("CalendarScreen", "F2", Listed("F2")),
    ("CalendarScreen", "G", Own(CALENDAR)),
    ("CalendarScreen", "Greater", Own(CALENDAR)),
    ("CalendarScreen", "Menu", Listed("Shift+F10")),
    ("CalendarScreen", "Minus", Own(CALENDAR)),
    ("CalendarScreen", "N", Own(CALENDAR)),
    ("CalendarScreen", "O", Own(CALENDAR)),
    ("CalendarScreen", "Period", Own(CALENDAR)),
    ("CalendarScreen", "Plus", Own(CALENDAR)),
    ("CalendarScreen", "Q", Own(CALENDAR)),
    ("CalendarScreen", "T", Own(CALENDAR)),
    ("CalendarScreen", "V", Own(CALENDAR)),
    ("CalendarWindow", "Ctrl+W", Own(CALENDAR)),
    ("ComposeView", "Alt+S", Own(WRITING)),
    ("ComposeView", "Ctrl+Enter", Own(WRITING)),
    ("ComposeView", "Ctrl+Return", Own(WRITING)),
    ("ComposeView", "Ctrl+S", Own(WRITING)),
    ("ComposeView", "Ctrl+Shift+A", Own(WRITING)),
    ("ComposeView", "Ctrl+Shift+B", Own(WRITING)),
    ("ComposeView", "Ctrl+Shift+C", Own(WRITING)),
    ("ComposeView", "Ctrl+Shift+D", Own(WRITING)),
    ("ComposeWindow", "Ctrl+W", Own(WRITING)),
    ("Dialog", "Alt+Left", Listed("Alt+Left")),
    ("Dialog", "Ctrl+[", Own(MAC)),
    ("EventForm", "Alt+S", Own(WRITING)),
    ("EventForm", "Ctrl+Enter", Own(WRITING)),
    ("EventForm", "Ctrl+Return", Own(WRITING)),
    ("EventForm", "Ctrl+Shift+A", Own(WRITING)),
    ("EventForm", "Ctrl+Shift+D", Own(WRITING)),
    ("EventWindow", "Ctrl+Shift+V", Own(CALENDAR)),
    ("FieldMenu", "F10", Listed("Shift+F10")),
    ("FieldMenu", "Menu", Listed("Shift+F10")),
    ("FilterChip", "Backspace", Own(HERE)),
    ("FilterChip", "Delete", Own(HERE)),
    ("FolderPane", "Alt", Own(MENU)),
    ("FolderPane", "Delete", Listed("Delete")),
    ("FolderPane", "F10", Listed("Shift+F10")),
    ("FolderPane", "F2", Listed("F2")),
    ("FolderPane", "Menu", Listed("Shift+F10")),
    ("Main", "Ctrl+W", Own(MAC)),
    ("MainScreen", "Alt+Left", Listed("Alt+Left")),
    ("MainScreen", "Ctrl+[", Own(MAC)),
    ("MainScreen", "Esc", Own(HERE)),
    ("MenuItem", "Alt", Own(TESTED)),
    ("MenuItem", "Ctrl", Own(TESTED)),
    ("MessageList", "A", Listed("Ctrl+A")),
    ("MessageList", "Ctrl", Listed("Ctrl+Space")),
    ("MessageList", "F10", Listed("Shift+F10")),
    ("MessageList", "Menu", Listed("Shift+F10")),
    ("MessageRow", "Ctrl", Own("a click with Ctrl, not a key")),
    ("MessageWindow", "Ctrl+W", Listed("Ctrl+W")),
    ("OutboxList", "Delete", Listed("Delete")),
    ("OwnKeys", "Alt", Own(MAC)),
    ("OwnKeys", "Backspace", Own(MAC)),
    ("OwnKeys", "Ctrl", Own(MAC)),
    ("OwnKeys", "V", Own(MAC)),
    ("PalettePanel", "Backspace", Own(HERE)),
    ("PickersManage", "Delete", Own(HERE)),
    ("PlainTextBox", "Ctrl", Own(TESTED)),
    ("RecipientChip", "Backspace", Own(HERE)),
    ("RecipientChip", "Delete", Own(HERE)),
    ("RecipientChip", "F2", Own(HERE)),
    ("RecipientField", "Alt", Own(TESTED)),
    ("RecipientField", "Backspace", Own(HERE)),
    ("RecipientField", "Ctrl", Own(TESTED)),
    ("RecipientField", "Delete", Own(TESTED)),
    ("RichTextArea", "Alt", Own(TESTED)),
    ("RichTextArea", "B", Own(WRITING)),
    ("RichTextArea", "Ctrl", Own(WRITING)),
    ("RichTextArea", "Ctrl+Shift+7", Own(WRITING)),
    ("RichTextArea", "Ctrl+Shift+8", Own(WRITING)),
    ("RichTextArea", "Ctrl+Shift+9", Own(WRITING)),
    ("RichTextArea", "Ctrl+\\", Own(WRITING)),
    ("RichTextArea", "F10", Listed("Shift+F10")),
    ("RichTextArea", "I", Own(WRITING)),
    ("RichTextArea", "Insert", Own("kept from overwriting")),
    ("RichTextArea", "K", Own(WRITING)),
    ("RichTextArea", "L", Own(WRITING)),
    ("RichTextArea", "Menu", Listed("Shift+F10")),
    ("RichTextArea", "StandardKey.Copy", Own(HERE)),
    ("RichTextArea", "StandardKey.Cut", Own(HERE)),
    ("RichTextArea", "StandardKey.Paste", Own(HERE)),
    ("RichTextArea", "StandardKey.Redo", Own(HERE)),
    ("RichTextArea", "U", Own(WRITING)),
    ("RichTextArea", "V", Own(WRITING)),
    ("RichTextArea", "Y", Own(WRITING)),
    ("SearchBox", "Delete", Own(HERE)),
    ("SearchResults", "F10", Listed("Shift+F10")),
    ("SearchResults", "Menu", Listed("Shift+F10")),
    ("SettingsDialog", "Ctrl+,", Listed("Ctrl+,")),
    ("Stepper", "Minus", Own(HERE)),
    ("Stepper", "Plus", Own(HERE)),
    ("ToastHost", "Ctrl+Z", Listed("Ctrl+Z")),
    ("ToastHost", "F6", Listed("F6")),
];

/// Keys that move, choose and close in every control, and so are not listed.
const EVERYWHERE: &[&str] = &[
    "Up", "Down", "Left", "Right", "Home", "End", "PageUp", "PageDown", "Return", "Enter", "Space",
    "Tab", "Backtab", "Escape",
];

/// Every key of the two lists; a line can have two.
fn listed() -> BTreeSet<&'static str> {
    shortcuts_on(Keyboard::Linux)
        .into_iter()
        .chain(message_window_shortcuts_on(Keyboard::Linux))
        .flat_map(|(_, lines)| lines)
        .flat_map(|line| line.keys.split(" / "))
        .collect()
}

#[test]
fn every_key_of_a_command_is_listed_or_an_exception() {
    let listed = listed();
    let keys: BTreeSet<&str> = COMMANDS
        .iter()
        .flat_map(|command| command.keys.iter().copied())
        .collect();
    for key in &keys {
        let excepted = NOT_LISTED.iter().any(|(not, _)| not == key);
        assert!(
            listed.contains(key) != excepted,
            "{key} has to be in the list or in NOT_LISTED, not both"
        );
    }
    for (key, why) in NOT_LISTED {
        assert!(keys.contains(key), "{key} is no key any more ({why})");
    }
}

/// The words after each `mark` in `text`.
fn after<'a>(text: &'a str, mark: &'a str) -> impl Iterator<Item = &'a str> {
    text.split(mark).skip(1).map(|rest| {
        rest.split(|letter: char| !letter.is_alphanumeric())
            .next()
            .unwrap_or("")
    })
}

/// The keys the code of a QML file names: `Key_Delete` as "Delete", "Ctrl+S" of a `Shortcut` as it
/// is, "StandardKey.Copy", and "Alt" and "Ctrl" where such a key is asked for.
fn handled(qml: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for line in qml.lines().map(str::trim) {
        if line.starts_with("//") {
            continue;
        }
        keys.extend(after(line, "Qt.Key_").map(str::to_owned));
        keys.extend(after(line, "StandardKey.").map(|key| format!("StandardKey.{key}")));
        for part in line.split("Keys.on").skip(1) {
            let name = part.split("Pressed").next().unwrap_or("");
            if !name.is_empty() && part.len() > name.len() {
                keys.insert(name.to_owned());
            }
        }
        for (modifier, name) in [("Qt.AltModifier", "Alt"), ("Qt.ControlModifier", "Ctrl")] {
            if line.contains(modifier) {
                keys.insert(name.to_owned());
            }
        }
        if line.starts_with("sequence") {
            let written = line.split('"').skip(1).step_by(2);
            keys.extend(written.map(|key| key.replace("\\\\", "\\")));
        }
    }
    keys.retain(|key| !EVERYWHERE.contains(&key.as_str()));
    keys
}

#[test]
fn every_key_the_interface_handles_is_listed_or_an_exception() {
    let listed = listed();
    let qml = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/qml");
    let mut found = BTreeSet::new();
    for folder in ["", "Controls", "Views"] {
        for entry in std::fs::read_dir(qml.join(folder)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|extension| extension == "qml") {
                let file = path.file_stem().unwrap().to_str().unwrap().to_owned();
                let text = std::fs::read_to_string(&path).unwrap();
                found.extend(handled(&text).into_iter().map(|key| (file.clone(), key)));
            }
        }
    }
    let known: BTreeSet<(String, String)> = HANDLED
        .iter()
        .map(|(file, key, _)| ((*file).to_owned(), (*key).to_owned()))
        .collect();
    let new: Vec<_> = found.difference(&known).collect();
    let gone: Vec<_> = known.difference(&found).collect();
    assert!(new.is_empty(), "in the list of shortcuts, or not? {new:?}");
    assert!(gone.is_empty(), "handled no more: {gone:?}");
    for (file, key, place) in HANDLED {
        match place {
            Listed(keys) => assert!(listed.contains(keys), "{file}, {key}: {keys} is not listed"),
            Own(why) => assert_ne!(*why, ""),
        }
    }
}
