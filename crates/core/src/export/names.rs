//! What the folders and files are called that mail is saved in. A folder's name and a subject are a stranger's text: every name goes
//! through [`SafeFileName`], and fits on Linux, Windows and macOS alike, as such a folder may be carried from one to another.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use jiff::tz::TimeZone;
use my_mail_model::{Folder, FolderId, SafeFileName, Timestamp, folder_tree};

/// A whole path of more than about 260 letters cannot be opened by many programs on Windows; so much is taken at most.
const PATH: usize = 240;

/// So long the name of a message's file is at most, and at least where the path before it is long.
const MESSAGE: usize = 120;
const LEAST_MESSAGE: usize = 40;

/// So long the folders in each other are together at most, and each of them.
const FOLDERS: usize = 120;
const FOLDER: usize = 60;
const LEAST_FOLDER: usize = 8;

/// The ending of a message.
pub(super) const EML: &str = ".eml";
/// What a mailbox file ends with, and one that is not whole yet.
pub(super) const MBOX: &str = ".mbox";
pub(super) const PART: &str = ".part";

/// The length of a name as Windows counts it.
fn length(name: &str) -> usize {
    name.encode_utf16().count()
}

/// The start of `text`, at most so long, never cut through a letter.
fn start(text: &str, most: usize) -> &str {
    let mut taken = 0;
    let end = text.char_indices().find(|(_, letter)| {
        taken += letter.len_utf16();
        taken > most
    });
    &text[..end.map_or(text.len(), |(at, _)| at)]
}

/// `name` as the name of one folder.
fn folder_name(name: &str, most: usize) -> String {
    let safe = SafeFileName::new(name);
    // Cut again where it is long: what was a device's name or a dot in the middle can then be at the end.
    let short = SafeFileName::new(start(safe.as_str(), most));
    short.as_str().to_owned()
}

/// A name for the folder of an account.
pub(super) fn account(name: &str) -> String {
    folder_name(name, FOLDER)
}

/// A name for the file of a calendar, or of the contacts; `usual` for one without a name.
pub(super) fn thing(name: &str, usual: &str) -> String {
    let name = if name.trim().is_empty() { usual } else { name };
    folder_name(name, FOLDER)
}

/// What two names have in common that Windows and macOS take for one.
pub(crate) fn key(name: &str) -> String {
    name.to_lowercase()
}

/// `stem` and `ending` with a number between them from the second on: "Offer.eml", "Offer 2.eml".
pub(crate) fn numbered(stem: &str, number: u32, ending: &str) -> String {
    match number {
        0 | 1 => format!("{stem}{ending}"),
        number => format!("{stem} {number}{ending}"),
    }
}

/// Where each folder goes, below the folder of the export; the ending of a file is not in it. Folders lie in each other as they do in the
/// account, and no two have the same place.
pub(super) fn places(folders: &[Folder]) -> HashMap<FolderId, PathBuf> {
    let rows = folder_tree(folders);
    let mut taken: HashSet<PathBuf> = HashSet::new();
    let mut places = HashMap::new();
    // The way to the row that is looked at.
    let mut above: Vec<PathBuf> = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        above.truncate(row.depth);
        let folder = &folders[row.index];
        // All in one branch are cut alike, so that a folder is in the one it was made for.
        let branch = rows[..=at].iter().rposition(|row| row.depth == 0);
        let branch = branch.unwrap_or(at);
        let inside = rows[branch + 1..].iter().take_while(|row| row.depth > 0);
        let deepest = inside.map(|row| row.depth).max().unwrap_or(0) + 1;
        let most = (FOLDERS / deepest).clamp(LEAST_FOLDER, FOLDER);
        let parent = above.last().cloned().unwrap_or_default();
        let name = folder_name(folder.name.as_str(), most);
        let mut path = parent.join(&name);
        for number in 2.. {
            // "Offers.mbox" as a folder would stand in the way of the file of "Offers".
            let own = |path: &Path, ending: &str| {
                let name = path.to_string_lossy();
                PathBuf::from(key(&format!("{name}{ending}")))
            };
            let all = [own(&path, ""), own(&path, MBOX), own(&path, ".mbox.part")];
            if all.iter().all(|path| !taken.contains(path)) {
                taken.extend(all);
                break;
            }
            path = parent.join(numbered(&name, number, ""));
        }
        places.insert(folder.id, path.clone());
        above.push(path);
    }
    places
}

/// The name of a message's file without its ending: "2014-03-03 10.12 Mara Rossi - Offer", for a folder whose path is so long.
pub(crate) fn message(
    date: Timestamp,
    from: Option<&str>,
    subject: &str,
    zone: &TimeZone,
    folder: usize,
) -> String {
    let when = jiff::Timestamp::from_millisecond(date.unix_millis()).ok();
    let when = when.map(|when| {
        zone.to_datetime(when)
            .strftime("%Y-%m-%d %H.%M")
            .to_string()
    });
    let from = from.map(str::trim).filter(|from| !from.is_empty());
    let subject = Some(subject.trim()).filter(|subject| !subject.is_empty());
    let who_and_what: Vec<&str> = from.into_iter().chain(subject).collect();
    let mut name = when.unwrap_or_default();
    if !who_and_what.is_empty() {
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(&who_and_what.join(" - "));
    }
    // The ending and a number have to fit too.
    let room = PATH.saturating_sub(folder + 1 + ".eml".len() + 5);
    let most = room.clamp(LEAST_MESSAGE, MESSAGE);
    folder_name(&name, most)
}

/// The start of a name, for a disk that takes less.
pub(super) fn shorter(name: &str) -> &str {
    start(name, LEAST_MESSAGE).trim_end_matches(['.', ' '])
}

/// How long a path is.
pub(super) fn path_length(path: &Path) -> usize {
    length(&path.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use my_mail_model::{AccountId, FolderName, FolderRole};
    use proptest::prelude::*;

    use super::*;

    fn folder(id: i64, name: &str, parent: Option<i64>, account: AccountId) -> Folder {
        Folder {
            id: FolderId::from_raw(id).unwrap(),
            account,
            server_id: format!("f{id}").parse().unwrap(),
            parent: parent.map(|parent| format!("f{parent}").parse().unwrap()),
            name: FolderName::new(name),
            role: FolderRole::Regular,
            unread: 0,
            total: 0,
            hidden: false,
        }
    }

    fn placed(all: &[(&str, Option<i64>)]) -> Vec<String> {
        let account = AccountId::random();
        let folders: Vec<_> = all
            .iter()
            .zip(1..)
            .map(|((name, parent), id)| folder(id, name, *parent, account))
            .collect();
        let places = places(&folders);
        let place = |folder: &Folder| places[&folder.id].to_str().unwrap().replace('\\', "/");
        folders.iter().map(place).collect()
    }

    #[test]
    fn folders_lie_in_each_other_as_they_do_in_the_account() {
        assert_eq!(
            placed(&[
                ("Projects", None),
                ("Hall", Some(1)),
                ("Offers", Some(2)),
                ("Hall", None)
            ]),
            ["Projects", "Projects/Hall", "Projects/Hall/Offers", "Hall"]
        );
    }

    #[test]
    fn no_two_folders_share_a_place_on_any_system() {
        assert_eq!(
            placed(&[
                ("Work", None),
                ("work", None),
                ("WORK ", None),
                ("a/b", None),
                ("a:b", None)
            ]),
            ["Work", "work 2", "WORK 3", "a_b", "a_b 2"]
        );
        // The file of the one and the folder of the other.
        assert_eq!(
            placed(&[
                ("Offers", None),
                ("Offers.mbox", None),
                ("Offers.mbox.part", None)
            ]),
            ["Offers", "Offers.mbox 2", "Offers.mbox.part 2"]
        );
    }

    #[test]
    fn a_folders_name_is_no_way_out() {
        assert_eq!(
            placed(&[
                ("..", None),
                ("../../etc", None),
                ("CON", None),
                (".hidden", None),
                ("a. . ", None)
            ]),
            ["attachment", "_.._etc", "_CON", "hidden", "a"]
        );
    }

    #[test]
    fn deep_folders_are_cut_and_stay_apart() {
        let long = "x".repeat(150);
        let mut all: Vec<(&str, Option<i64>)> = vec![(&long, None)];
        all.extend((1..15).map(|above| (long.as_str(), Some(above))));
        all.push((&long, Some(14)));
        let placed = placed(&all);
        assert!(
            placed
                .iter()
                .all(|path| path.len() <= 15 * (LEAST_FOLDER + 3)),
            "{placed:?}"
        );
        let all: HashSet<_> = placed.iter().collect();
        assert_eq!(all.len(), placed.len());
        assert!(placed[1].starts_with(&placed[0]));
    }

    #[test]
    fn a_message_is_called_by_its_date_sender_and_subject() {
        let zone = TimeZone::fixed(jiff::tz::offset(1));
        let date = Timestamp::from_unix_millis(1_393_837_920_000);
        let name = |from, subject| message(date, from, subject, &zone, 50);
        assert_eq!(
            name(Some("Mara Rossi"), "Offer"),
            "2014-03-03 10.12 Mara Rossi - Offer"
        );
        assert_eq!(name(None, "Offer"), "2014-03-03 10.12 Offer");
        assert_eq!(name(Some(" "), " "), "2014-03-03 10.12");
        assert_eq!(
            name(Some("a/b"), "Re: \u{202e}gpj.exe\r\n?"),
            "2014-03-03 10.12 a_b - Re_ gpj.exe _"
        );
        let long = "long ".repeat(100);
        assert!(length(&name(None, &long)) <= MESSAGE);
        assert!(length(&message(date, None, &long, &zone, 5000)) <= LEAST_MESSAGE);
        assert_eq!(
            shorter("2014-03-03 10.12 Mara Rossi and others . x"),
            "2014-03-03 10.12 Mara Rossi and others"
        );
        assert_eq!(shorter("Offer"), "Offer");
        // A date no calendar has.
        let never = Timestamp::from_unix_millis(i64::MAX);
        assert_eq!(message(never, None, "Offer", &zone, 0), "Offer");
        assert_eq!(message(never, None, "", &zone, 0), "attachment");
    }

    #[test]
    fn numbers_begin_with_the_second() {
        assert_eq!(numbered("Offer", 1, ".eml"), "Offer.eml");
        assert_eq!(numbered("Offer", 2, ".eml"), "Offer 2.eml");
    }

    proptest! {
        #[test]
        fn any_name_is_one_component(from in any::<String>(), subject in any::<String>(), folder in 0..400_usize) {
            let date = Timestamp::from_unix_millis(1_393_837_920_000);
            let name = message(date, Some(&from), &subject, &TimeZone::UTC, folder);
            prop_assert!(!name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|', '\0']));
            prop_assert!(!name.ends_with(['.', ' ']) && !name.starts_with(['.', '-']));
            prop_assert!(name.len() <= 200 && Path::new(&name).components().count() == 1);
        }

        #[test]
        fn places_are_always_different(names in prop::collection::vec("[aA. ]{0,3}", 1..12), above in prop::collection::vec(0..12_i64, 12)) {
            let all: Vec<_> = names.iter().zip(&above).map(|(name, above)| (name.as_str(), Some(*above))).collect();
            let placed: Vec<_> = placed(&all).iter().map(|path| key(path)).collect();
            let different: HashSet<_> = placed.iter().collect();
            prop_assert_eq!(different.len(), placed.len());
        }
    }
}
