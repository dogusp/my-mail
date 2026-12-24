//! The menu bar of a Mac (`docs/DESIGN.md` §3.46). What is in it is the application's; this file says how it is described, and
//! `menu_bar/macos.rs` hands it to the system.
//!
//! While a window has the keyboard, keys are the window's business as everywhere, and the bar only shows them. Without one the bar
//! answers them itself.

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::install;

/// A menu. How many entries it has and of which kind never changes; their names and whether they can be done now do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    /// Its name in the bar.
    pub title: String,
    /// What it is to the system.
    pub role: Role,
    /// What is in it.
    pub entries: Vec<Entry>,
}

/// Which menus the system adds something to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// None.
    Plain,
    /// The open windows.
    Window,
    /// The field that searches all menus.
    Help,
}

/// A line of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Between two groups.
    Separator,
    /// One of ours.
    Item(Item),
    /// One the system does itself, called this.
    System(System, String),
    /// A menu in the menu.
    Menu(Menu),
}

/// A line that does something of ours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// What it is called.
    pub title: String,
    /// Its keys in Qt's notation, "" for none.
    pub keys: &'static str,
    /// Whether it can be done now.
    pub enabled: bool,
    /// Whether it has a tick.
    pub checked: bool,
    /// What it does.
    pub does: Does,
}

/// What a line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// The application is told this name.
    Command(&'static str),
    /// Its keys are pressed: what they do depends on where the keyboard is, as with the keys themselves.
    Press,
}

/// What macOS does itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// Other programs' services.
    Services,
    /// Hides the program.
    Hide,
    /// Hides all others.
    HideOthers,
    /// Shows them again.
    ShowAll,
    /// Ends the program.
    Quit,
    /// Closes the window in front.
    Close,
    /// Puts it into the Dock.
    Minimise,
    /// Makes it as large as it needs, or back.
    Zoom,
    /// Full screen on or off.
    FullScreen,
    /// All windows of the program before others'.
    AllToFront,
}

/// Keys as macOS takes them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // the four keys there are
pub struct Keys {
    /// The key itself.
    pub key: String,
    /// ⌃.
    pub control: bool,
    /// ⌥.
    pub option: bool,
    /// ⇧.
    pub shift: bool,
    /// ⌘.
    pub command: bool,
}

impl Keys {
    /// Reads Qt's notation, in which "Ctrl" is ⌘ and "Meta" is ⌃ on a Mac. `None` for "" and for a key that has no sign of its own
    /// in a menu.
    #[must_use]
    pub fn read(written: &str) -> Option<Self> {
        let mut keys = Self {
            key: String::new(),
            control: false,
            option: false,
            shift: false,
            command: false,
        };
        let mut rest = written;
        // The key itself can be a plus.
        while let Some((modifier, after)) =
            rest.split_once('+').filter(|(_, after)| !after.is_empty())
        {
            match modifier {
                "Meta" => keys.control = true,
                "Alt" => keys.option = true,
                "Shift" => keys.shift = true,
                "Ctrl" => keys.command = true,
                _ => return None,
            }
            rest = after;
        }
        keys.key = match rest {
            // Apple's numbers for them.
            "Backspace" => "\u{8}".to_owned(),
            "Tab" => "\t".to_owned(),
            "Return" => "\r".to_owned(),
            one if one.chars().count() == 1 => one.to_lowercase(),
            _ => return None,
        };
        Some(keys)
    }
}

/// The names of the lines that a press of `pressed` means, for when no window has the keyboard.
#[must_use]
pub fn meant(menus: &[Menu], pressed: &Keys) -> Option<&'static str> {
    menus
        .iter()
        .flat_map(|menu| &menu.entries)
        .find_map(|entry| match entry {
            Entry::Item(Item {
                keys,
                enabled: true,
                does: Does::Command(name),
                ..
            }) if Keys::read(keys).as_ref() == Some(pressed) => Some(*name),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(key: &str, [control, option, shift, command]: [bool; 4]) -> Keys {
        Keys {
            key: key.to_owned(),
            control,
            option,
            shift,
            command,
        }
    }

    #[test]
    fn qts_notation_is_read() {
        for (written, read) in [
            ("Ctrl+N", Some(keys("n", [false, false, false, true]))),
            ("Meta+E", Some(keys("e", [true, false, false, false]))),
            (
                "Alt+Shift+Ctrl+V",
                Some(keys("v", [false, true, true, true])),
            ),
            ("Ctrl++", Some(keys("+", [false, false, false, true]))),
            ("Ctrl+-", Some(keys("-", [false, false, false, true]))),
            ("Backspace", Some(keys("\u{8}", [false; 4]))),
            ("Meta+Tab", Some(keys("\t", [true, false, false, false]))),
            ("?", Some(keys("?", [false; 4]))),
            ("", None),
            ("F2", None),
            ("Hyper+A", None),
        ] {
            assert_eq!(Keys::read(written), read, "{written}");
        }
    }

    #[test]
    fn without_a_window_keys_mean_what_can_be_done() {
        let item = |keys, enabled, does| {
            Entry::Item(Item {
                title: String::new(),
                keys,
                enabled,
                checked: false,
                does,
            })
        };
        let menus = [Menu {
            title: "File".to_owned(),
            role: Role::Plain,
            entries: vec![
                Entry::Separator,
                item("Ctrl+N", true, Does::Command("new-mail")),
                item("Ctrl+R", false, Does::Command("reply")),
                item("Ctrl+C", true, Does::Press),
            ],
        }];
        let meant = |written| meant(&menus, &Keys::read(written).unwrap());
        assert_eq!(meant("Ctrl+N"), Some("new-mail"));
        for nothing in ["Ctrl+R", "Ctrl+C", "Ctrl+Shift+N"] {
            assert_eq!(meant(nothing), None, "{nothing}");
        }
    }
}
