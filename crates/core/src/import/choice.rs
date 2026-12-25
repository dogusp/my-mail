//! What comes in, and under which names: the folders of a source with their ticks, and the folders they become at the server.
//! Pure.

use std::collections::{HashMap, HashSet};

use my_mail_import::{AskedLabel, Folder, FolderId, Means, Overview, Role, Sum};
use my_mail_model::FolderName;
use my_mail_store::{FileText, FolderState, ImportFolder};

/// How a tick stands beside a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportTick {
    /// Nothing of it comes in, or there is nothing.
    Off,
    /// Some of the folders in it do.
    Part,
    /// All of it does.
    On,
}

/// A folder of the source, for the first step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// Which.
    pub(crate) folder: FolderId,
    /// Its name; empty for messages that lie in the source itself.
    pub(crate) name: FolderName,
    /// What it is used for.
    pub(crate) role: Option<Role>,
    /// How deep it is; 0 directly in the source.
    pub(crate) depth: usize,
    /// What is in it, without the folders in it.
    pub(crate) sum: Sum,
    /// Whether its own messages come in.
    is_wanted: bool,
    /// The row it is in.
    parent: Option<usize>,
    /// The first row after it and all that is in it.
    end: usize,
}

/// What the user chose of a source.
#[derive(Debug, Clone, Default)]
pub(crate) struct Choice {
    rows: Vec<Row>,
}

impl Choice {
    /// Everything that was found, but deleted mail and junk.
    pub(crate) fn new(overview: &Overview) -> Self {
        let folders = overview.folders();
        let mut inside: HashMap<Option<FolderId>, Vec<usize>> = HashMap::new();
        for (index, folder) in folders.iter().enumerate() {
            inside.entry(folder.parent).or_default().push(index);
        }
        let mut rows: Vec<Row> = Vec::with_capacity(folders.len());
        // What is still to come, the next one last; `None` ends the folder that is open.
        let mut open = Vec::new();
        let mut ahead: Vec<Option<&Folder>> = Vec::new();
        let within = |parent| {
            let found = inside.get(&parent).map_or(&[][..], Vec::as_slice);
            found
                .iter()
                .rev()
                .filter_map(|index| folders.get(*index))
                .map(Some)
        };
        ahead.extend(within(None));
        while let Some(next) = ahead.pop() {
            let Some(folder) = next else {
                let end = rows.len();
                if let Some(row) = open.pop().and_then(|index: usize| rows.get_mut(index)) {
                    row.end = end;
                }
                continue;
            };
            let index = rows.len();
            rows.push(Row {
                folder: folder.id,
                name: folder.name.clone(),
                role: folder.role,
                depth: open.len(),
                sum: overview.sum(folder.id),
                is_wanted: !matches!(folder.role, Some(Role::Deleted | Role::Junk)),
                parent: open.last().copied(),
                end: index + 1,
            });
            open.push(index);
            ahead.push(None);
            ahead.extend(within(Some(folder.id)));
        }
        Self { rows }
    }

    /// The folders, each before those in it.
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Ticks a folder with all that is in it, or takes the tick away.
    pub(crate) fn want(&mut self, folder: FolderId, is_wanted: bool) {
        let Some(index) = self.rows.iter().position(|row| row.folder == folder) else {
            return;
        };
        let end = self.rows.get(index).map_or(index, |row| row.end);
        for row in self.rows.iter_mut().take(end).skip(index) {
            row.is_wanted = is_wanted;
        }
    }

    /// How the tick of the row `index` stands. Folders without a message do not count, unless all are.
    pub(crate) fn tick(&self, index: usize) -> ImportTick {
        let Some(own) = self.rows.get(index) else {
            return ImportTick::Off;
        };
        let (mut on, mut off) = (false, false);
        for row in self.rows.iter().take(own.end).skip(index) {
            if row.sum.messages > 0 {
                on |= row.is_wanted;
                off |= !row.is_wanted;
            }
        }
        match (on, off) {
            (true, true) => ImportTick::Part,
            (true, false) => ImportTick::On,
            (false, false) if own.is_wanted => ImportTick::On,
            (false, _) => ImportTick::Off,
        }
    }

    /// Whether the messages of a folder come in.
    pub(crate) fn is_wanted(&self, folder: FolderId) -> bool {
        let mut rows = self.rows.iter();
        rows.any(|row| row.folder == folder && row.is_wanted)
    }

    /// What comes in.
    pub(crate) fn sum(&self) -> Sum {
        let mut sum = Sum::default();
        for row in self.rows.iter().filter(|row| row.is_wanted) {
            sum.messages += row.sum.messages;
            sum.bytes = sum.bytes.saturating_add(row.sum.bytes);
            sum.first = [sum.first, row.sum.first].into_iter().flatten().min();
            sum.last = [sum.last, row.sum.last].into_iter().flatten().max();
        }
        sum
    }

    /// All folders as the store keeps them, each with the path it gets, if it needs a place at the server.
    pub(crate) fn folders(&self, rules: &Rules) -> Vec<ImportFolder> {
        let places = self.places(rules).into_iter();
        let mut paths: HashMap<_, _> = places.map(|place| (place.folder, place.path)).collect();
        let folders = self.rows.iter().map(|row| ImportFolder {
            folder: row.folder.0,
            parent: row
                .parent
                .and_then(|parent| self.rows.get(parent))
                .map(|parent| parent.folder.0),
            name: row.name.clone(),
            role: row.role.map(|role| role_word(role).to_owned()),
            is_wanted: row.is_wanted,
            messages: row.sum.messages,
            bytes: row.sum.bytes,
            path: paths
                .remove(&row.folder)
                .map(|path| FileText::new(path_text(&path))),
            state: FolderState::Wanted,
        });
        folders.collect()
    }

    /// The folders that have to be there for what comes in, below the one everything goes into, each after the one it is in.
    /// Messages that lie in the source itself go into that one, with no path.
    pub(crate) fn places(&self, rules: &Rules) -> Vec<Place> {
        let mut is_needed = vec![false; self.rows.len()];
        for (index, row) in self.rows.iter().enumerate().rev() {
            let own = row.is_wanted && row.sum.messages > 0;
            let below = is_needed.get(index).copied().unwrap_or_default();
            if let Some(needed) = is_needed.get_mut(index) {
                *needed = own || below;
            }
            if (own || below)
                && let Some(parent) = row.parent.and_then(|parent| is_needed.get_mut(parent))
            {
                *parent = true;
            }
        }
        let mut names = Names::default();
        // Where each row went: the path it is in, and its own name.
        let mut paths: HashMap<usize, Vec<String>> = HashMap::new();
        let mut places = Vec::new();
        for (index, row) in self.rows.iter().enumerate() {
            if is_needed.get(index) != Some(&true) {
                continue;
            }
            let parent = row.parent.and_then(|parent| paths.get(&parent));
            let mut path = parent.cloned().unwrap_or_default();
            if row.folder != FolderId::TOP {
                let mut name = rules.clean(row.name.as_str());
                if path.len() >= rules.levels
                    && let Some(above) = path.pop()
                {
                    name = format!("{above} - {name}");
                }
                let name = names.take(&path, &name, rules.bytes);
                path.push(name);
            }
            paths.insert(index, path.clone());
            places.push(Place {
                folder: row.folder,
                path,
            });
        }
        places
    }
}

/// A path as it is stored: the names can hold any character.
fn path_text(path: &[String]) -> String {
    serde_json::Value::from(path).to_string()
}

/// What a folder is used for, as it is stored.
const fn role_word(role: Role) -> &'static str {
    match role {
        Role::Deleted => "deleted",
        Role::Junk => "junk",
        Role::Sent => "sent",
        Role::Outbox => "outbox",
        Role::Drafts => "drafts",
        Role::Found => "found",
        _ => "other",
    }
}

/// Where a folder of the source goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// The folder.
    pub(crate) folder: FolderId,
    /// The names of the folders at the server, below the one everything goes into; its own is the last.
    pub(crate) path: Vec<String>,
}

/// What a server lets a folder be called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rules {
    /// What stands between a folder and one in it, if that is a letter of the name there.
    pub(crate) separator: Option<char>,
    /// How many folders can be in each other, below the one everything goes into. At least one.
    pub(crate) levels: usize,
    /// The most bytes of a name.
    pub(crate) bytes: usize,
}

impl Rules {
    pub(super) fn clean(&self, name: &str) -> String {
        let name: String = name
            .chars()
            .map(|letter| {
                if Some(letter) == self.separator {
                    '-'
                } else {
                    letter
                }
            })
            .filter(|letter| !letter.is_control())
            .collect();
        let name = shorten(name.trim(), self.bytes);
        // A name of dots alone is a place on the disk to some servers.
        if name.chars().all(|letter| letter == '.') {
            "Folder".to_owned()
        } else {
            name.to_owned()
        }
    }
}

/// As much of a text as fits into so many bytes, without blanks at its end.
fn shorten(text: &str, bytes: usize) -> &str {
    text.get(..text.floor_char_boundary(bytes))
        .unwrap_or_default()
        .trim_end()
}

/// The names that are taken in each folder. Two that differ only in case are one to many servers.
#[derive(Debug, Default)]
struct Names {
    taken: HashSet<(Vec<String>, String)>,
    /// The last number each name got, so that a thousand equal names are not all tried again.
    numbers: HashMap<(Vec<String>, String), u32>,
}

impl Names {
    fn take(&mut self, within: &[String], name: &str, bytes: usize) -> String {
        let key = |name: &str| (within.to_vec(), name.to_lowercase());
        let name = shorten(name, bytes);
        if self.taken.insert(key(name)) {
            return name.to_owned();
        }
        let number = self.numbers.entry(key(name)).or_insert(1);
        loop {
            *number += 1;
            let numbered = numbered(name, *number, bytes);
            if self.taken.insert(key(&numbered)) {
                return numbered;
            }
        }
    }
}

/// "Travel 2", in so many bytes.
pub(super) fn numbered(name: &str, number: u32, bytes: usize) -> String {
    let end = format!(" {number}");
    format!("{}{end}", shorten(name, bytes.saturating_sub(end.len())))
}

/// The name of the new folder: that of the file, without its ending.
pub(crate) fn new_name(files: &[&str]) -> String {
    let [file] = files else {
        return "Imported mail".to_owned();
    };
    let name = match file.rsplit_once('.') {
        Some((name, ending))
            if !name.is_empty()
                && ["pst", "mbox", "eml", "ics", "vcf"]
                    .contains(&ending.to_ascii_lowercase().as_str()) =>
        {
            name
        }
        _ => file,
    };
    format!("Imported from {name}")
}

/// `name`, with a number when one of `taken` is called so already.
pub(crate) fn free_name<'a>(
    name: &str,
    taken: impl IntoIterator<Item = &'a str>,
    rules: &Rules,
) -> String {
    let mut names = Names::default();
    names.taken.extend(
        taken
            .into_iter()
            .map(|name| (Vec::new(), name.to_lowercase())),
    );
    names.take(&[], &rules.clean(name), rules.bytes)
}

/// Puts the labels that are asked about in the order they stand in: what may be deleted mail or junk first, as a wrong
/// answer there loses mail, then the most frequent.
pub(crate) fn order(labels: &mut [AskedLabel]) {
    let rank = |label: &AskedLabel| match label.guess {
        Some(Means::Deleted) => 0,
        Some(Means::Junk) => 1,
        _ => 2,
    };
    labels.sort_by_key(|label| (rank(label), std::cmp::Reverse(label.count)));
}

#[cfg(test)]
mod tests {
    use my_mail_import::{Entry, Found, Key};
    use proptest::prelude::*;

    use super::ImportTick::{Off, On, Part};
    use super::*;

    const RULES: Rules = Rules {
        separator: Some('/'),
        levels: 10,
        bytes: 200,
    };

    type Made<'a> = (u32, Option<u32>, &'a str, Option<Role>, u64);

    /// Folders by number, parent, name, role and how many messages are in each.
    fn choice(folders: &[Made<'_>]) -> Choice {
        let mut overview = Overview::default();
        for (id, parent, name, role, messages) in folders {
            overview.add(&Found::Folder(Folder {
                id: FolderId(*id),
                parent: parent.map(FolderId),
                name: FolderName::new(name),
                role: *role,
            }));
            let entry = Entry {
                key: Key { file: 0, at: 0 },
                folder: FolderId(*id),
                date: None,
                size: 10,
            };
            let entries = (0..*messages).map(|_| entry.clone()).collect();
            overview.add(&Found::Messages(entries));
        }
        Choice::new(&overview)
    }

    fn paths(choice: &Choice, rules: &Rules) -> Vec<(u32, String)> {
        let places = choice.places(rules).into_iter();
        places
            .map(|place| (place.folder.0, place.path.join("|")))
            .collect()
    }

    #[test]
    fn deleted_mail_and_junk_are_off_at_first() {
        let mut choice = choice(&[
            (1, None, "Inbox", None, 3),
            (2, None, "Bin", Some(Role::Deleted), 5),
            (3, Some(1), "Work", None, 2),
            (4, Some(2), "Old", Some(Role::Deleted), 1),
            (5, None, "Junk", Some(Role::Junk), 7),
            (6, None, "Sent", Some(Role::Sent), 0),
        ]);
        let ids = |choice: &Choice| {
            let rows = choice.rows().iter();
            rows.map(|row| (row.folder.0, row.depth))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(&choice),
            [(1, 0), (3, 1), (2, 0), (4, 1), (5, 0), (6, 0)]
        );
        let ticks = |choice: &Choice| (0..7).map(|row| choice.tick(row)).collect::<Vec<_>>();
        assert_eq!(ticks(&choice), [On, On, Off, Off, Off, On, Off]);
        assert_eq!((choice.sum().messages, choice.sum().bytes), (5, 50));

        choice.want(FolderId(4), true);
        choice.want(FolderId(1), false);
        choice.want(FolderId(6), false);
        choice.want(FolderId(99), true);
        assert_eq!(ticks(&choice), [Off, Off, Part, On, Off, Off, Off]);
        assert!(choice.is_wanted(FolderId(4)) && !choice.is_wanted(FolderId(2)));
        assert!(!choice.is_wanted(FolderId(99)));
        assert_eq!(choice.sum().messages, 1);
        // The folder it is in comes along, without its messages.
        assert_eq!(
            paths(&choice, &RULES),
            [(2, "Bin".to_owned()), (4, "Bin|Old".to_owned())]
        );
        choice.want(FolderId(2), true);
        assert_eq!(ticks(&choice)[2..4], [On, On]);
        choice.want(FolderId(4), false);
        assert_eq!(ticks(&choice)[2..4], [Part, Off]);
    }

    #[test]
    fn messages_in_the_source_itself_have_no_path() {
        let choice = choice(&[(0, None, "", None, 1), (1, None, "a", None, 1)]);
        assert_eq!(
            paths(&choice, &RULES),
            [(0, String::new()), (1, "a".to_owned())]
        );
    }

    #[test]
    fn names_are_fit_for_the_server() {
        let long = "ü".repeat(200);
        let choice = choice(&[
            (1, None, "a/b", None, 1),
            (2, None, "A-B", None, 1),
            (3, None, "a-b 2", None, 1),
            (4, None, "..", None, 1),
            (5, None, "", None, 1),
            (6, None, &long, None, 1),
            (7, None, &long, None, 1),
            (8, Some(1), "a-b", None, 1),
        ]);
        let names: Vec<_> = paths(&choice, &RULES)
            .into_iter()
            .map(|own| own.1)
            .collect();
        let half = "ü".repeat(100);
        let numbered = format!("{} 2", "ü".repeat(99));
        assert_eq!(
            names,
            [
                "a-b", "a-b|a-b", "A-B 2", "a-b 2 2", "Folder", "Folder 2", &half, &numbered
            ]
        );
        let dots = Rules {
            separator: Some('.'),
            ..RULES
        };
        assert_eq!(dots.clean("a.b/c"), "a-b/c");
        assert_eq!(
            Rules {
                separator: None,
                ..RULES
            }
            .clean("a/b"),
            "a/b"
        );
    }

    #[test]
    fn what_is_too_deep_stands_beside_its_folder() {
        let choice = choice(&[
            (1, None, "a", None, 0),
            (2, Some(1), "b", None, 1),
            (3, Some(2), "c", None, 1),
            (4, Some(3), "d", None, 1),
            (5, Some(1), "b - c", None, 1),
        ]);
        let two = Rules { levels: 2, ..RULES };
        let names: Vec<_> = paths(&choice, &two).into_iter().map(|own| own.1).collect();
        assert_eq!(names, ["a", "a|b", "a|b - c", "a|b - c - d", "a|b - c 2"]);
    }

    #[test]
    fn the_new_folder_has_the_name_of_the_file() {
        assert_eq!(new_name(&["old-mail.pst"]), "Imported from old-mail");
        assert_eq!(new_name(&["Takeout.MBOX"]), "Imported from Takeout");
        assert_eq!(new_name(&["example.com"]), "Imported from example.com");
        assert_eq!(new_name(&[".mbox"]), "Imported from .mbox");
        assert_eq!(new_name(&["a", "b"]), "Imported mail");
        let taken = ["imported from a", "Imported from a 2"];
        assert_eq!(
            free_name("Imported from a", taken, &RULES),
            "Imported from a 3"
        );
        assert_eq!(
            free_name("Imported from b", taken, &RULES),
            "Imported from b"
        );
    }

    #[test]
    fn labels_that_can_lose_mail_come_first() {
        let label = |label: &str, count, guess| AskedLabel {
            label: label.to_owned(),
            count,
            guess,
        };
        let mut labels = [
            label("a", 9, None),
            label("b", 12, Some(Means::Sent)),
            label("c", 1, Some(Means::Junk)),
            label("d", 2, Some(Means::Deleted)),
            label("e", 5, Some(Means::Deleted)),
        ];
        order(&mut labels);
        let names = labels.map(|label| label.label);
        assert_eq!(names, ["e", "d", "c", "b", "a"]);
    }

    proptest! {
        /// Whatever the folders are called and however deep they are: each has a place of its own, that fits, inside one
        /// that comes before it.
        #[test]
        fn every_folder_has_its_own_place(
            folders in prop::collection::vec((any::<prop::sample::Index>(), any::<bool>(), "[aA/. ü]{0,9}"), 1..40),
            levels in 1..4_usize,
        ) {
            let folders: Vec<_> = (1..).zip(&folders).map(|(id, (parent, is_top, name))| {
                let parent = (id > 1 && !is_top).then(|| u32::try_from(parent.index(id as usize - 1) + 1).unwrap());
                (id, parent, name.as_str(), None, 1)
            }).collect();
            let rules = Rules { separator: Some('/'), levels, bytes: 8 };
            let places = choice(&folders).places(&rules);
            prop_assert_eq!(places.len(), folders.len());
            let mut seen = HashSet::new();
            for place in &places {
                prop_assert!((1..=levels).contains(&place.path.len()));
                let last = place.path.last().unwrap();
                prop_assert!(!last.is_empty() && last.len() <= 8 && !last.contains('/') && last.trim() == last);
                let above = place.path[..place.path.len() - 1].join("/").to_lowercase();
                prop_assert!(above.is_empty() || seen.contains(&above));
                prop_assert!(seen.insert(place.path.join("/").to_lowercase()));
            }
        }
    }
}
