//! The settings that are kept between runs, and how they are written in the settings file.
//!
//! The file is JSON that a person can read and edit, so it is read forgivingly: a value that is
//! missing or makes no sense is the default, and what this version does not know (a newer
//! version's setting) is kept as it is when the file is written again.

use std::ops::RangeInclusive;

use serde_json::{Map, Value};

/// The widths a pane can have, in the interface's pixels. Far wider than any the interface
/// allows, which fits them to its window: this only keeps nonsense out.
const PANE_WIDTHS: RangeInclusive<u32> = 1..=10_000;

/// How tightly the lists are drawn (`docs/DESIGN.md` §3.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Density {
    /// Three lines a message, with an avatar.
    #[default]
    Comfortable,
    /// Two lines a message.
    Compact,
}

impl Density {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }
}

/// The user's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Settings {
    /// The folder pane's width as the user dragged it; `None` for the design's own.
    pub folder_pane_width: Option<u32>,
    /// The message list's width, the same way.
    pub list_pane_width: Option<u32>,
    /// Whether the folder pane is shown in a window wide enough for it.
    pub folder_pane_shown: bool,
    /// How tightly the lists are drawn.
    pub density: Density,
    /// Whether the message list shows the first words of each message.
    pub previews: bool,
    /// Whether the message list shows conversations
    /// ([`ListView::grouping`](my_mail_model::ListView::grouping)).
    pub conversations: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folder_pane_width: None,
            list_pane_width: None,
            folder_pane_shown: true,
            density: Density::Comfortable,
            previews: true,
            conversations: true,
        }
    }
}

/// One setting with its new value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingChange {
    /// [`Settings::folder_pane_width`]; `None` goes back to the design's.
    FolderPaneWidth(Option<u32>),
    /// [`Settings::list_pane_width`]; `None` goes back to the design's.
    ListPaneWidth(Option<u32>),
    /// [`Settings::folder_pane_shown`].
    FolderPaneShown(bool),
    /// [`Settings::density`].
    Density(Density),
    /// [`Settings::previews`].
    Previews(bool),
    /// [`Settings::conversations`].
    Conversations(bool),
}

const FOLDER_PANE_WIDTH: &str = "folder_pane_width";
const LIST_PANE_WIDTH: &str = "list_pane_width";
const FOLDER_PANE_SHOWN: &str = "folder_pane_shown";
const DENSITY: &str = "density";
const PREVIEWS: &str = "previews";
const CONVERSATIONS: &str = "conversations";

impl Settings {
    /// The settings a file's JSON object says.
    pub(super) fn read(file: &Map<String, Value>) -> Self {
        let default = Self::default();
        let width = |name| {
            file.get(name)
                .and_then(Value::as_u64)
                .and_then(|width| u32::try_from(width).ok())
                .filter(|width| PANE_WIDTHS.contains(width))
        };
        let switch = |name, default| file.get(name).and_then(Value::as_bool).unwrap_or(default);
        Self {
            folder_pane_width: width(FOLDER_PANE_WIDTH),
            list_pane_width: width(LIST_PANE_WIDTH),
            folder_pane_shown: switch(FOLDER_PANE_SHOWN, default.folder_pane_shown),
            density: match file.get(DENSITY).and_then(Value::as_str) {
                Some("compact") => Density::Compact,
                Some("comfortable") => Density::Comfortable,
                _ => default.density,
            },
            previews: switch(PREVIEWS, default.previews),
            conversations: switch(CONVERSATIONS, default.conversations),
        }
    }

    /// Writes the settings into a file's JSON object, leaving everything else in it alone.
    pub(super) fn write(&self, file: &mut Map<String, Value>) {
        for (name, width) in [
            (FOLDER_PANE_WIDTH, self.folder_pane_width),
            (LIST_PANE_WIDTH, self.list_pane_width),
        ] {
            match width {
                Some(width) => file.insert(name.to_owned(), width.into()),
                None => file.remove(name),
            };
        }
        for (name, value) in [
            (FOLDER_PANE_SHOWN, self.folder_pane_shown.into()),
            (DENSITY, self.density.as_str().into()),
            (PREVIEWS, self.previews.into()),
            (CONVERSATIONS, self.conversations.into()),
        ] {
            file.insert(name.to_owned(), value);
        }
    }

    /// The settings after `change`. A width that makes no sense changes nothing.
    pub(super) fn after(mut self, change: SettingChange) -> Self {
        let sane = |width: &Option<u32>| width.is_none_or(|width| PANE_WIDTHS.contains(&width));
        match change {
            SettingChange::FolderPaneWidth(width) if sane(&width) => {
                self.folder_pane_width = width;
            }
            SettingChange::ListPaneWidth(width) if sane(&width) => self.list_pane_width = width,
            SettingChange::FolderPaneWidth(_) | SettingChange::ListPaneWidth(_) => {}
            SettingChange::FolderPaneShown(shown) => self.folder_pane_shown = shown,
            SettingChange::Density(density) => self.density = density,
            SettingChange::Previews(shown) => self.previews = shown,
            SettingChange::Conversations(shown) => self.conversations = shown,
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    fn object(value: Value) -> Map<String, Value> {
        let Value::Object(map) = value else {
            panic!("not an object");
        };
        map
    }

    #[test]
    fn nothing_written_is_the_default() {
        assert_eq!(Settings::read(&Map::new()), Settings::default());
    }

    #[test]
    fn a_value_that_makes_no_sense_is_the_default_and_spoils_no_other() {
        let file = object(json!({
            "folder_pane_width": "wide", "list_pane_width": 400, "folder_pane_shown": 1,
            "density": "tiny", "previews": false, "conversations": null
        }));
        let expected = Settings {
            list_pane_width: Some(400),
            previews: false,
            ..Settings::default()
        };
        assert_eq!(Settings::read(&file), expected);
        for width in [
            json!(0),
            json!(-5),
            json!(10_001),
            json!(3.5),
            json!(1_u64 << 40),
        ] {
            let file = object(json!({ "folder_pane_width": width }));
            assert_eq!(Settings::read(&file), Settings::default());
        }
    }

    #[test]
    fn every_change_changes_its_setting() {
        let mut settings = Settings::default();
        for change in [
            SettingChange::FolderPaneWidth(Some(250)),
            SettingChange::ListPaneWidth(Some(410)),
            SettingChange::FolderPaneShown(false),
            SettingChange::Density(Density::Compact),
            SettingChange::Previews(false),
            SettingChange::Conversations(false),
        ] {
            let after = settings.after(change);
            assert_ne!(after, settings, "{change:?}");
            assert_eq!(after.after(change), after);
            settings = after;
        }
        let expected = Settings {
            folder_pane_width: Some(250),
            list_pane_width: Some(410),
            folder_pane_shown: false,
            density: Density::Compact,
            previews: false,
            conversations: false,
        };
        assert_eq!(settings, expected);
        for nonsense in [Some(0), Some(10_001)] {
            assert_eq!(
                settings.after(SettingChange::FolderPaneWidth(nonsense)),
                settings
            );
            assert_eq!(
                settings.after(SettingChange::ListPaneWidth(nonsense)),
                settings
            );
        }
        let reset = settings.after(SettingChange::FolderPaneWidth(None));
        assert_eq!(reset.folder_pane_width, None);
    }

    fn settings() -> impl Strategy<Value = Settings> {
        let width = || proptest::option::of(PANE_WIDTHS);
        (width(), width(), any::<[bool; 4]>()).prop_map(|(folders, list, on)| Settings {
            folder_pane_width: folders,
            list_pane_width: list,
            folder_pane_shown: on[0],
            density: if on[1] {
                Density::Compact
            } else {
                Density::Comfortable
            },
            previews: on[2],
            conversations: on[3],
        })
    }

    proptest! {
        #[test]
        fn settings_are_read_as_written(first in settings(), second in settings()) {
            let mut file = object(json!({ "from_a_newer_version": [1, 2] }));
            first.write(&mut file);
            prop_assert_eq!(Settings::read(&file), first);
            second.write(&mut file);
            prop_assert_eq!(Settings::read(&file), second);
            prop_assert_eq!(&file["from_a_newer_version"], &json!([1, 2]));
        }
    }
}
