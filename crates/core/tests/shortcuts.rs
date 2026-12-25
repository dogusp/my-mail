//! The list of shortcuts (`?`) has every key there is: each key of the commands, and each key the
//! interface handles itself, is in it or among the exceptions here, with the reason. And the other way:
//! what it lists for the calendar, the contacts and the rules is done there.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use my_mail_core::commands::{
    COMMANDS, KeyPlace, Keyboard, PLACE_KEYS, message_window_shortcuts_on, place_keys, shortcuts_on,
};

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
    ("CalendarQuestionDialog", "Ctrl+Enter", Listed("Ctrl+Enter")),
    (
        "CalendarQuestionDialog",
        "Ctrl+Return",
        Listed("Ctrl+Enter"),
    ),
    ("CalendarScreen", "F10", Listed("Shift+F10")),
    ("CalendarScreen", "Menu", Listed("Shift+F10")),
    ("CalendarWindow", "Ctrl+W", Listed("Ctrl+W")),
    ("ComposeEncrypt", "Alt", Own(WRITING)),
    ("ComposeView", "Alt+S", Own(WRITING)),
    ("ComposeView", "Ctrl+Enter", Own(WRITING)),
    ("ComposeView", "Ctrl+Return", Own(WRITING)),
    ("ComposeView", "Ctrl+S", Own(WRITING)),
    ("ComposeView", "Ctrl+Shift+A", Own(WRITING)),
    ("ComposeView", "Ctrl+Shift+B", Own(WRITING)),
    ("ComposeView", "Ctrl+Shift+C", Own(WRITING)),
    ("ComposeView", "Ctrl+Shift+D", Own(WRITING)),
    ("ComposeView", "Ctrl+Shift+Y", Own(WRITING)),
    ("ComposeWindow", "Ctrl+W", Own(WRITING)),
    ("ContactFormDialog", "Ctrl+S", Listed("Ctrl+S")),
    ("ContactsList", "A", Listed("Ctrl+A")),
    ("ContactsList", "Ctrl", Listed("Ctrl+Space")),
    ("ContactsList", "F10", Listed("Shift+F10")),
    ("ContactsList", "Menu", Listed("Shift+F10")),
    ("ContactsPlaces", "Delete", Listed("Delete")),
    ("ContactsPlaces", "F10", Listed("Shift+F10")),
    ("ContactsPlaces", "F2", Listed("F2")),
    ("ContactsPlaces", "Menu", Listed("Shift+F10")),
    ("ContactsScreen", "Alt", Listed("Alt+Left")),
    ("Dialog", "Alt+Left", Listed("Alt+Left")),
    ("Dialog", "Ctrl+[", Own(MAC)),
    ("EventForm", "Alt+S", Own(WRITING)),
    ("EventForm", "Ctrl+Enter", Listed("Ctrl+Enter")),
    ("EventForm", "Ctrl+Return", Listed("Ctrl+Enter")),
    ("EventForm", "Ctrl+Shift+A", Own(WRITING)),
    ("EventForm", "Ctrl+Shift+D", Own(WRITING)),
    ("FieldMenu", "F10", Listed("Shift+F10")),
    ("FieldMenu", "Menu", Listed("Shift+F10")),
    ("FilesFolders", "Alt", Own(TESTED)),
    ("FilesFolders", "Ctrl", Own(TESTED)),
    ("FilesLabels", "Alt", Own(HERE)),
    ("FilesLabels", "Ctrl", Own(TESTED)),
    ("FilterChip", "Backspace", Own(HERE)),
    ("FilterChip", "Delete", Own(HERE)),
    ("FolderPane", "Alt", Own(MENU)),
    ("FolderPane", "Delete", Listed("Delete")),
    ("FolderPane", "F10", Listed("Shift+F10")),
    ("FolderPane", "F2", Listed("F2")),
    ("FolderPane", "Menu", Listed("Shift+F10")),
    ("Main", "Ctrl+W", Own(MAC)),
    ("MainScreen", "Alt+Left", Listed("Alt+Left")),
    ("MainScreen", "Ctrl", Listed("Ctrl+N")),
    ("MainScreen", "Ctrl+[", Own(MAC)),
    ("MainScreen", "Esc", Own(HERE)),
    ("MainScreen", "N", Listed("Ctrl+N")),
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
    ("RecipientChip", "F10", Listed("Shift+F10")),
    ("RecipientChip", "F2", Own(HERE)),
    ("RecipientChip", "Menu", Listed("Shift+F10")),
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
    ("RulesEditor", "Ctrl+S", Listed("Ctrl+S")),
    ("SearchBox", "Delete", Own(HERE)),
    ("SearchResults", "F10", Listed("Shift+F10")),
    ("SearchResults", "Menu", Listed("Shift+F10")),
    ("SettingsDialog", "Ctrl+,", Listed("Ctrl+,")),
    ("SettingsPeople", "Delete", Own(HERE)),
    ("SettingsRules", "F10", Listed("Shift+F10")),
    ("SettingsRules", "Menu", Listed("Shift+F10")),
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
        // What the core's table gives is no key of the file's own.
        if line.starts_with("sequence") && !line.contains("Session.placeKey(") {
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

fn qml(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/qml");
    std::fs::read_to_string(path.join(file)).unwrap()
}

/// The code of a function of a QML file.
fn function<'a>(text: &'a str, name: &str) -> &'a str {
    let start = text
        .find(&format!("function {name}("))
        .unwrap_or_else(|| panic!("no function {name}"));
    let line = text[..start].rfind('\n').map_or(0, |at| at + 1);
    // It ends with the brace that stands as far in as it begins.
    let end = format!("\n{}}}\n", &text[line..start]);
    &text[start..start + text[start..].find(&end).unwrap()]
}

/// What a `switch` or an `if` in it does something for.
fn cases(code: &str) -> Vec<&str> {
    ["case \"", "action === \""]
        .into_iter()
        .flat_map(|mark| code.split(mark).skip(1))
        .map(|rest| rest.split('"').next().unwrap())
        .collect()
}

/// What the views do for the keys of their place: the file, and the functions that do it.
const DONE: &[(KeyPlace, &str, &[&str])] = &[
    (
        KeyPlace::Calendar,
        "Views/CalendarScreen.qml",
        &["runInGrid", "goAnywhere"],
    ),
    (KeyPlace::Contacts, "Views/ContactsScreen.qml", &["run"]),
    (KeyPlace::Rules, "Views/SettingsRules.qml", &["run"]),
];

/// Where a form hears a key of its place.
const IN_FORMS: &[(KeyPlace, &str, &str, &str)] = &[
    (KeyPlace::Calendar, "send", "EventForm", "Ctrl+Enter"),
    (KeyPlace::Calendar, "close", "CalendarWindow", "Ctrl+W"),
    (KeyPlace::Contacts, "save", "ContactFormDialog", "Ctrl+S"),
    (KeyPlace::Rules, "save", "RulesEditor", "Ctrl+S"),
];

#[test]
fn what_is_listed_for_a_place_is_done_there_and_the_other_way() {
    for (place, file, functions) in DONE {
        let text = qml(file);
        let mut done: Vec<&str> = functions
            .iter()
            .flat_map(|name| cases(function(&text, name)))
            .collect();
        done.sort_unstable();
        let mut listed: Vec<&str> = place_keys(*place)
            .filter(|one| !one.in_form)
            .map(|one| one.id)
            .collect();
        listed.sort_unstable();
        // Each of them once.
        assert_eq!(done, listed, "{file}");
        assert!(
            text.contains(&format!("Session.placeAction(\"{}\", ", place.id())),
            "{file} asks the core what a key does"
        );
    }
    // What is heard wherever the keyboard is in the calendar is named twice there.
    let calendar = qml("Views/CalendarScreen.qml");
    let named = function(&calendar, "isAnywhere").split('"');
    let named: BTreeSet<&str> = named.skip(1).step_by(2).collect();
    let done: BTreeSet<&str> = cases(function(&calendar, "goAnywhere"))
        .into_iter()
        .collect();
    assert_eq!(named, done);
}

#[test]
fn what_a_form_hears_is_listed_as_its_key() {
    let forms = PLACE_KEYS.iter().filter(|one| one.in_form);
    let listed: Vec<_> = forms.map(|one| (one.place, one.id)).collect();
    let heard: Vec<_> = IN_FORMS
        .iter()
        .map(|(place, id, ..)| (*place, *id))
        .collect();
    assert_eq!(listed, heard);
    for (place, id, file, key) in IN_FORMS {
        let mut of_place = place_keys(*place);
        let one = of_place.find(|one| one.id == *id).unwrap();
        // The same on a Mac, where Ctrl is written for ⌘.
        for keyboard in [Keyboard::Linux, Keyboard::Mac] {
            assert_eq!(one.first_on(keyboard), *key, "{file}");
        }
        assert!(
            handled(&qml(&format!("Views/{file}.qml"))).contains(*key),
            "{file}"
        );
    }
}

/// No view asks for something the table doesn't have, for the words behind a button.
#[test]
fn what_the_views_ask_the_table_for_is_in_it() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/qml/Views");
    let mut asked = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for call in text.split("Session.placeKey(\"").skip(1) {
            let (place, rest) = call.split_once("\", ").unwrap();
            let place = KeyPlace::named(place).unwrap_or_else(|| panic!("{place}"));
            // The views of the bar are named by a variable.
            let id = rest.strip_prefix('"').and_then(|rest| rest.split_once('"'));
            if let Some((id, _)) = id {
                let is_there = place_keys(place).any(|one| one.id == id);
                assert!(is_there, "{}: {id}", path.display());
                asked += 1;
            }
        }
    }
    assert!(asked > 10, "they were found: {asked}");
}

/// The QML tests press keys against a stand-in of the core, which has the same table.
#[test]
fn the_stand_in_has_the_same_keys() {
    let text = qml("tests/mock/Session.qml");
    let (_, rest) = text.split_once("// place keys: start\n").unwrap();
    let (written, _) = rest.split_once("        // place keys: end").unwrap();
    let list = |keys: &[&str]| {
        let quoted: Vec<String> = keys.iter().map(|key| format!("\"{key}\"")).collect();
        format!("[{}]", quoted.join(", "))
    };
    let mut wanted = String::new();
    for one in PLACE_KEYS {
        writeln!(
            wanted,
            "        [\"{}\", \"{}\", {}, {}, {}],",
            one.place.id(),
            one.id,
            list(one.keys),
            list(one.keys_on(Keyboard::Mac)),
            one.in_form
        )
        .unwrap();
    }
    assert!(
        written == wanted,
        "app/qml/tests/mock/Session.qml, between the two marks, has to be:\n{wanted}"
    );
}
