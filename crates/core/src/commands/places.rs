//! The keys that the calendar, the contacts and the rules have of their own (DESIGN §4.4 to §4.7). They are no commands: what they do is about
//! what is chosen there. The views ask what a key does, and the shortcut list, the menus and the guide read the same table, so they never
//! disagree.

use super::{Group, Keyboard};

/// Where keys are heard that mean something else elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyPlace {
    /// The calendar.
    Calendar,
    /// The contacts.
    Contacts,
    /// The list of rules.
    Rules,
}

impl KeyPlace {
    /// Every one.
    pub const ALL: [Self; 3] = [Self::Calendar, Self::Contacts, Self::Rules];

    /// Its name in the interface.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Calendar => "calendar",
            Self::Contacts => "contacts",
            Self::Rules => "rules",
        }
    }

    /// The one the interface names so.
    #[must_use]
    pub fn named(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|place| place.id() == id)
    }

    /// Its part of the shortcut list.
    #[must_use]
    pub const fn group(self) -> Group {
        match self {
            Self::Calendar => Group::Calendar,
            Self::Contacts => Group::Contacts,
            Self::Rules => Group::Rules,
        }
    }
}

/// What keys do in a place.
#[derive(Debug, Clone, Copy)]
pub struct PlaceKey {
    /// Where.
    pub place: KeyPlace,
    /// What the view does, by its name.
    pub id: &'static str,
    /// The same in the shortcut list.
    pub name: &'static str,
    /// The keys on Linux and Windows, the one shown first. The others are the same key on other keyboards, or a second one.
    pub keys: &'static [&'static str],
    /// The keys of a Mac, where they are others.
    pub mac: Option<&'static [&'static str]>,
    /// A form or an editor hears it, and not the place itself: it has no meaning outside of it.
    pub in_form: bool,
}

impl PlaceKey {
    const fn new(
        place: KeyPlace,
        id: &'static str,
        name: &'static str,
        keys: &'static [&'static str],
    ) -> Self {
        Self {
            place,
            id,
            name,
            keys,
            mac: None,
            in_form: false,
        }
    }

    const fn mac(self, keys: &'static [&'static str]) -> Self {
        Self {
            mac: Some(keys),
            ..self
        }
    }

    const fn in_form(self) -> Self {
        Self {
            in_form: true,
            ..self
        }
    }

    /// The keys on that system.
    #[must_use]
    pub const fn keys_on(&self, keyboard: Keyboard) -> &'static [&'static str] {
        match self.mac {
            Some(keys) if matches!(keyboard, Keyboard::Mac) => keys,
            _ => self.keys,
        }
    }

    /// The one that is shown there; every line has one.
    #[must_use]
    pub const fn first_on(&self, keyboard: Keyboard) -> &'static str {
        match self.keys_on(keyboard) {
            [first, ..] => first,
            [] => "",
        }
    }
}

const fn calendar(id: &'static str, name: &'static str, keys: &'static [&'static str]) -> PlaceKey {
    PlaceKey::new(KeyPlace::Calendar, id, name, keys)
}

const fn contacts(id: &'static str, name: &'static str, keys: &'static [&'static str]) -> PlaceKey {
    PlaceKey::new(KeyPlace::Contacts, id, name, keys)
}

const fn rules(id: &'static str, name: &'static str, keys: &'static [&'static str]) -> PlaceKey {
    PlaceKey::new(KeyPlace::Rules, id, name, keys)
}

/// All of them, in the order of the shortcut list. Written as Qt writes keys: `Ctrl` is ⌘ and `Meta` is ⌃ on a Mac.
#[rustfmt::skip] // a table
pub const PLACE_KEYS: &[PlaceKey] = &[
    calendar("new-event", "New event", &["Ctrl+N"]),
    calendar("new-meeting", "New meeting", &["Ctrl+Shift+Q"]).mac(&["Ctrl+Alt+N"]),
    calendar("day", "Day", &["Ctrl+Alt+1"]),
    calendar("work-week", "Work week", &["Ctrl+Alt+2"]),
    calendar("week", "Week", &["Ctrl+Alt+3"]),
    calendar("month", "Month", &["Ctrl+Alt+4"]),
    calendar("agenda", "Agenda", &["Ctrl+Alt+5"]),
    calendar("today", "Today", &["Ctrl+T", "Alt+Shift+Home"]).mac(&["Ctrl+T"]),
    calendar("go-to-date", "Go to a date", &["Ctrl+G"]).mac(&["Ctrl+Shift+T"]),
    calendar("earlier", "Earlier", &["Ctrl+Left"]).mac(&["Ctrl+Alt+Left"]),
    calendar("later", "Later", &["Ctrl+Right"]).mac(&["Ctrl+Alt+Right"]),
    calendar("week-back", "A week back", &["Alt+Up"]).mac(&["Ctrl+Alt+Up"]),
    calendar("week-on", "A week on", &["Alt+Down"]).mac(&["Ctrl+Alt+Down"]),
    calendar("month-back", "A month back", &["Alt+PgUp"]).mac(&["Ctrl+Alt+PgUp"]),
    calendar("month-on", "A month on", &["Alt+PgDown"]).mac(&["Ctrl+Alt+PgDown"]),
    // With Shift another sign stands on the key of the full stop on many keyboards.
    calendar("next-event", "Next event", &["Ctrl+.", "Ctrl+>", "Ctrl+:"]).mac(&["Meta+]"]),
    calendar("previous-event", "Previous event", &["Ctrl+Shift+.", "Ctrl+Shift+>", "Ctrl+Shift+:"]).mac(&["Meta+["]),
    calendar("open-window", "Open in its own window", &["Ctrl+O"]),
    calendar("rename", "Change the title", &["F2"]),
    calendar("delete", "Delete, cancel or decline", &["Delete"]).mac(&["Backspace", "Delete"]),
    calendar("shorter", "Shorter", &["Shift+Up"]),
    calendar("longer", "Longer", &["Shift+Down"]),
    calendar("move-earlier", "Move it earlier", &["Ctrl+Shift+Up"]).mac(&["Meta+Alt+Up"]),
    calendar("move-later", "Move it later", &["Ctrl+Shift+Down"]).mac(&["Meta+Alt+Down"]),
    calendar("move-day-back", "Move it a day back", &["Ctrl+Shift+Left"]).mac(&["Meta+Alt+Left"]),
    calendar("move-day-on", "Move it a day on", &["Ctrl+Shift+Right"]).mac(&["Meta+Alt+Right"]),
    calendar("move-to-calendar", "Move to a calendar…", &["Ctrl+Shift+V"]).mac(&["Ctrl+Shift+M"]),
    // Plus is on a key of its own, or needs Shift.
    calendar("taller", "Taller hours", &["Ctrl++", "Ctrl+=", "Ctrl+Shift++", "Ctrl+Shift+="]),
    calendar("lower", "Lower hours", &["Ctrl+-"]),
    calendar("send", "Send or save", &["Ctrl+Enter", "Alt+S"]).in_form(),
    calendar("close", "Close and keep", &["Ctrl+W"]).in_form(),

    contacts("new-contact", "New contact", &["Ctrl+N"]),
    contacts("write", "Write to the person", &["Ctrl+R"]),
    contacts("edit", "Edit", &["F2"]),
    contacts("delete", "Delete", &["Delete"]).mac(&["Backspace", "Delete"]),
    contacts("save", "Save", &["Ctrl+S"]).in_form(),

    rules("up", "Move up", &["Alt+Up"]),
    rules("down", "Move down", &["Alt+Down"]),
    rules("switch", "Switch it on or off", &["Space"]),
    rules("edit", "Edit", &["Enter"]),
    rules("delete", "Delete", &["Delete"]).mac(&["Backspace", "Delete"]),
    rules("save", "Save", &["Ctrl+S"]).in_form(),
];

/// The lines of a place.
pub fn place_keys(place: KeyPlace) -> impl Iterator<Item = &'static PlaceKey> {
    PLACE_KEYS.iter().filter(move |one| one.place == place)
}

/// The key that is shown for `id` in `place` on the system my-mail runs on; "" for what has none.
#[must_use]
pub fn place_key(place: KeyPlace, id: &str) -> &'static str {
    place_keys(place)
        .find(|one| one.id == id)
        .map_or("", |one| one.first_on(Keyboard::OWN))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::super::signs;
    use super::*;

    const DESIGN: &str = include_str!("../../../../docs/DESIGN.md");

    fn part(from: &str, to: &str) -> &'static str {
        let start = DESIGN.find(from).unwrap();
        &DESIGN[start..start + DESIGN[start..].find(to).unwrap()]
    }

    fn section(place: KeyPlace) -> &'static str {
        match place {
            KeyPlace::Calendar => part("### 4.4", "### 4.5"),
            KeyPlace::Contacts => part("### 4.5", "### 4.6"),
            KeyPlace::Rules => part("### 4.6", "### 4.7"),
        }
    }

    /// A key as the tables of the design write it, where one line there stands for several.
    fn written(key: &str) -> String {
        key.replace("PgUp", "Page Up")
            .replace("PgDown", "Page Down")
    }

    #[test]
    fn in_a_place_a_key_does_one_thing() {
        for keyboard in [Keyboard::Linux, Keyboard::Windows, Keyboard::Mac] {
            for place in KeyPlace::ALL {
                let (mut ids, mut keys) = (HashSet::new(), HashSet::new());
                for one in place_keys(place) {
                    assert!(ids.insert(one.id), "{}", one.id);
                    assert!(!one.name.is_empty() && !one.first_on(keyboard).is_empty());
                    for key in one.keys_on(keyboard) {
                        assert!(keys.insert(*key), "{place:?} on {keyboard:?}: {key}");
                    }
                }
                assert_eq!(KeyPlace::named(place.id()), Some(place));
            }
        }
        assert_eq!(KeyPlace::named("mail"), None);
        assert_eq!(place_key(KeyPlace::Contacts, "edit"), "F2");
        assert_eq!(place_key(KeyPlace::Contacts, "nonsense"), "");
    }

    /// Every key is in the design's table of its place.
    #[test]
    fn the_keys_are_the_designs() {
        for one in PLACE_KEYS {
            let section = section(one.place);
            let key = one.keys[0];
            let is_there = match key {
                "Ctrl+Alt+2" | "Ctrl+Alt+3" | "Ctrl+Alt+4" | "Ctrl+Alt+5" => {
                    section.contains("`Ctrl+Alt+1` … `5`")
                }
                "Ctrl+Shift+Up" | "Ctrl+Shift+Down" | "Ctrl+Shift+Left" | "Ctrl+Shift+Right" => {
                    section.contains("`Ctrl+Shift+arrows`")
                }
                key => section.contains(&format!("`{}`", written(key))),
            };
            assert!(is_there, "{:?}, {}: {key}", one.place, one.id);
        }
    }

    /// And every key of those tables is one of the place's, or here with the reason.
    #[test]
    fn the_designs_keys_are_all_there() {
        // What moves, opens and closes everywhere is not in the list either.
        let everywhere = [
            "Up",
            "Down",
            "Left",
            "Right",
            "Home",
            "End",
            "Page Up",
            "Page Down",
            "Enter",
            "Esc",
            // Among those that choose something in a list, and so is this one in the calendars' own.
            "Space",
            // The list has it with what can be selected.
            "Menu",
            "Shift+F10",
            // Four lines, and five.
            "Ctrl+Shift+arrows",
            "5",
            // In the writing window.
            "Ctrl+Shift+Y",
        ];
        for place in KeyPlace::ALL {
            let keys: HashSet<String> = place_keys(place)
                .flat_map(|one| one.keys)
                .map(|key| written(key))
                .collect();
            let rows = section(place)
                .lines()
                .filter(|line| line.starts_with("| `"));
            let mut read = 0;
            for row in rows {
                let cell = row.split(" | ").next().unwrap();
                for key in cell.split('`').skip(1).step_by(2) {
                    read += 1;
                    assert!(
                        keys.contains(key) || everywhere.contains(&key),
                        "{place:?}: {key} of the design does nothing"
                    );
                }
            }
            assert!(read > 5, "{place:?}: the table was found");
        }
    }

    #[test]
    fn a_mac_s_keys_are_the_designs_too() {
        let table = part("### 4.7", "## 5.");
        for one in PLACE_KEYS {
            let key = one.first_on(Keyboard::Mac);
            let sign = signs(key);
            let is_there = match key {
                "Ctrl+Alt+2" | "Ctrl+Alt+3" | "Ctrl+Alt+4" => table.contains("⌥⌘1 … ⌥⌘5"),
                "Meta+Alt+Up" | "Meta+Alt+Down" | "Meta+Alt+Left" | "Meta+Alt+Right" => {
                    table.contains("⌃⌥ and the arrows")
                }
                // "The arrows, ↩, Space, `F2`, ⇧ with the arrows and typing are the same everywhere."
                "Shift+Up" | "Shift+Down" | "Space" | "Enter" | "F2" => one.mac.is_none(),
                _ => table.contains(&sign),
            };
            assert!(is_there, "{:?}, {}: {sign}", one.place, one.id);
        }
        // Apple's own come first: quit, hide, minimise, log out, the services and changing the desktop.
        for key in PLACE_KEYS.iter().flat_map(|one| one.keys_on(Keyboard::Mac)) {
            let taken = [
                "Ctrl+Q",
                "Ctrl+H",
                "Ctrl+M",
                "Ctrl+Alt+H",
                "Ctrl+Space",
                "Ctrl+Shift+Q",
                "Ctrl+?",
                "Ctrl+Shift+A",
                "Ctrl+Shift+C",
                "Meta+Left",
                "Meta+Right",
                "Meta+Up",
                "Meta+Down",
            ];
            assert!(!taken.contains(key), "{key}");
        }
    }
}
