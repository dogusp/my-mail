//! What the shortcut sheet lists (DESIGN §3.14): the keys of the core's commands that the interface
//! has, and what a search finds among them. Plain Rust, tested without Qt.

use my_mail_core::commands::{
    COMMANDS, Group, KeyPlace, find_shortcuts, message_window_shortcuts, shortcuts, with_first,
};
use my_mail_core::utf16_marks;

use super::acting::Acting;

/// A line of the sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) name: &'static str,
    pub(crate) keys: &'static str,
    /// Where the name has what was typed.
    pub(crate) marks: String,
    /// "also: mark", when another word of the command was found.
    pub(crate) note: String,
}

/// A group of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Section {
    pub(crate) title: &'static str,
    pub(crate) column: i32,
    pub(crate) lines: Vec<Line>,
}

/// The sheet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Sheet {
    pub(crate) sections: Vec<Section>,
    /// What is said when nothing was found.
    pub(crate) empty_text: String,
    /// "3 shortcuts" while something is searched for.
    pub(crate) count_text: String,
}

/// What a screen reader is told of a search: that it found nothing, if so, and what is marked.
pub(crate) fn heard(nothing: &str, marked: &str) -> String {
    let stop = if nothing.is_empty() || nothing.ends_with('.') {
        ""
    } else {
        "."
    };
    format!("{nothing}{stop} {marked}").trim().to_owned()
}

/// The bytes of `name` where it has `wanted`, whatever the case; `None` when it has not.
pub(crate) fn found(name: &str, wanted: &str) -> Option<std::ops::Range<usize>> {
    let wanted: Vec<char> = wanted.trim().chars().flat_map(char::to_lowercase).collect();
    if wanted.is_empty() {
        return None;
    }
    // Each lower-case letter with the bytes of the letter it comes from.
    let letters: Vec<(char, usize, usize)> = name
        .char_indices()
        .flat_map(|(at, letter)| {
            let end = at + letter.len_utf8();
            letter.to_lowercase().map(move |lower| (lower, at, end))
        })
        .collect();
    let at = letters.windows(wanted.len()).position(|window| {
        window
            .iter()
            .map(|letter| letter.0)
            .eq(wanted.iter().copied())
    })?;
    Some(letters[at].1..letters[at + wanted.len() - 1].2)
}

/// The same as marks for QML; empty when it was not found.
pub(crate) fn marks(name: &str, wanted: &str) -> String {
    found(name, wanted).map_or_else(String::new, |range| utf16_marks(name, &[range]))
}

/// The sheet for what was typed, in the main window with the keys of the `place` that is shown first, or in that of a single message.
pub(crate) fn sheet(text: &str, in_window: bool, place: Option<KeyPlace>) -> Sheet {
    let wanted = text.trim();
    let mut groups = if in_window {
        message_window_shortcuts()
    } else {
        with_first(shortcuts(), place)
    };
    if !wanted.is_empty() {
        groups = find_shortcuts(groups, wanted);
    }
    let nothing = Acting::default();
    // Keys of what is not built yet would do nothing.
    let works = |group: Group, keys: &str| {
        // In a place the key is not the command's.
        if group.place().is_some() {
            return true;
        }
        let mut owners = COMMANDS
            .iter()
            .filter(|command| command.own_keys().first() == Some(&keys));
        owners.clone().next().is_none() || owners.any(|command| nothing.offered(command.id))
    };
    let mut sections = Vec::new();
    for (group, lines) in groups {
        let lines: Vec<Line> = lines
            .into_iter()
            .filter(|line| works(group, line.keys))
            .map(|line| {
                let marks = marks(line.name, wanted);
                let by_name = !marks.is_empty() || found(line.keys, wanted).is_some();
                let note = if wanted.is_empty() || by_name || group.place().is_some() {
                    String::new()
                } else {
                    other_word(line.keys, wanted)
                };
                Line {
                    name: line.name,
                    keys: line.keys,
                    marks,
                    note,
                }
            })
            .collect();
        if !lines.is_empty() {
            sections.push(Section {
                title: group.title(),
                column: match group {
                    // The window's three groups have a column each.
                    Group::Writing if in_window => 1,
                    group if place.is_some() && group.place() == place => 0,
                    group => i32::try_from(group.column()).unwrap_or(0),
                },
                lines,
            });
        }
    }
    let count: usize = sections.iter().map(|section| section.lines.len()).sum();
    Sheet {
        empty_text: if count == 0 {
            format!("No shortcut matches “{wanted}”.")
        } else {
            String::new()
        },
        count_text: match count {
            _ if wanted.is_empty() => String::new(),
            0 => String::new(),
            1 => "1 shortcut".to_owned(),
            count => format!("{count} shortcuts"),
        },
        sections,
    }
}

/// The other word of the command that was found.
fn other_word(keys: &str, wanted: &str) -> String {
    COMMANDS
        .iter()
        .filter(|command| command.own_keys().first() == Some(&keys))
        .flat_map(|command| command.words)
        .find(|word| found(word, wanted).is_some())
        .map_or_else(String::new, |word| format!("also: {word}"))
}

#[cfg(test)]
mod tests {
    use my_mail_core::commands::{CommandId, command};

    use super::*;

    fn names(sheet: &Sheet) -> Vec<&'static str> {
        let lines = sheet.sections.iter().flat_map(|section| &section.lines);
        lines.map(|line| line.name).collect()
    }

    #[test]
    fn everything_that_works_is_listed_in_groups() {
        let all = sheet("", false, None);
        assert_eq!(all.sections[0].title, "Messages");
        assert_eq!((all.empty_text.as_str(), all.count_text.as_str()), ("", ""));
        let names = names(&all);
        assert!(names.contains(&"Archive") && names.contains(&"Undo"));
        assert!(names.contains(&"Reply") && names.contains(&"New mail"));
        assert!(all.sections.iter().all(|section| section.column < 3));
    }

    #[test]
    fn the_keys_of_the_place_that_is_shown_come_first() {
        let first = |place| {
            let all = sheet("", false, place);
            let titles: Vec<_> = all.sections.iter().map(|section| section.title).collect();
            for title in ["Messages", "Calendar", "Contacts", "Rules"] {
                assert!(titles.contains(&title), "{title}");
            }
            (all.sections[0].title, all.sections[0].column)
        };
        assert_eq!(first(None), ("Messages", 0));
        assert_eq!(first(Some(KeyPlace::Calendar)), ("Calendar", 0));
        assert_eq!(first(Some(KeyPlace::Contacts)), ("Contacts", 0));
        // What a search finds keeps that order.
        let new = sheet("ctrl+n", false, Some(KeyPlace::Contacts));
        assert_eq!(names(&new), ["New contact", "New mail", "New event"]);
        assert_eq!(
            sheet("", true, Some(KeyPlace::Calendar)).sections[0].title,
            "Messages"
        );
    }

    #[test]
    fn a_search_marks_what_it_found() {
        let found = sheet("archi", false, None);
        assert_eq!(names(&found), ["Archive"]);
        assert_eq!(found.sections[0].lines[0].marks, "0+5");
        assert_eq!(found.count_text, "1 shortcut");
        let other = sheet("trash", false, None);
        assert_eq!(names(&other)[0], "Delete");
        assert_eq!(other.sections[0].lines[0].note, "also: trash");
        let keys = sheet(command(CommandId::Archive).shown_keys(), false, None);
        assert_eq!(names(&keys), ["Archive"]);
        assert_eq!(keys.sections[0].lines[0].note, "");
        let none = sheet("xyz", false, None);
        assert_eq!(none.sections, [] as [Section; 0]);
        assert_eq!(none.empty_text, "No shortcut matches “xyz”.");
        assert_eq!(none.count_text, "");
    }

    #[test]
    fn the_window_of_a_message_lists_its_own_keys() {
        let all = sheet("", true, None);
        let columns: Vec<_> = all
            .sections
            .iter()
            .map(|one| (one.title, one.column))
            .collect();
        assert_eq!(columns, [("Messages", 0), ("Writing", 1), ("Window", 2)]);
        let names = names(&all);
        assert!(names.contains(&"Archive") && names.contains(&"Close this window"));
        assert!(!names.contains(&"Search") && !names.contains(&"Settings"));
        assert_eq!(
            sheet("inbox", true, None).empty_text,
            "No shortcut matches “inbox”."
        );
    }

    #[test]
    fn letters_are_found_whatever_their_case_and_length() {
        assert_eq!(found("Çeşme", "çeş"), Some(0..5));
        assert_eq!(found("Reports", "PORT"), Some(2..6));
        assert_eq!(found("Reports", " "), None);
        assert_eq!(found("", "a"), None);
        // "İ" becomes two letters in lower case; the mark is the whole letter.
        assert_eq!(found("İstanbul", "i"), Some(0..2));
        assert_eq!(marks("👍 Travel", "travel"), "3+6");
    }
}
