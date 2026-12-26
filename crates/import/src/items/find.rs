//! The calendars and contacts in what a person chose.
//!
//! Google Takeout has them as `Calendar/<name>.ics` and as `Contacts/<group>/<group>.vcf`, with everybody in one of the groups again. Its layout
//! was not seen in a real export; nothing here depends on it but that the same contact is written the same way each time.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read as _, Seek as _};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::index::MOST_PIECES;
use super::{ItemKind, Place, Shelf};
use crate::error::OpenError;
use crate::record::{FileRecord, Print, SavedPath};
use crate::system;

/// The most files that are gone through, and the most folders in one another.
const MOST_FILES: usize = 100_000;
const MOST_DEPTH: usize = 64;

/// What was found.
#[derive(Debug)]
pub struct Finds {
    /// Each calendar and each file of contacts, in the order of their paths. An empty calendar is among them; contacts that are in
    /// another file already are not.
    pub shelves: Vec<Shelf>,
    /// Files with such a name that could not be read, or are something else.
    pub unreadable: u64,
    /// Links, which are not followed.
    pub links: u64,
    /// Files and folders that were not looked at because there are too many.
    pub rest: u64,
    /// The files the shelves are from, also those of which nothing is left.
    pub(crate) files: Vec<FileRecord>,
    /// How many events and contacts there may still be, in all of them.
    left: usize,
}

impl Default for Finds {
    fn default() -> Self {
        Self {
            shelves: Vec::new(),
            unreadable: 0,
            links: 0,
            rest: 0,
            files: Vec::new(),
            left: MOST_PIECES,
        }
    }
}

/// Looks for calendars and contacts in `places`: files, and folders with all that is in them. Other files are passed over; the look for mail
/// names them. A file that a person chose is read whatever it is called. One that another program changes or takes away meanwhile is left out
/// and counted; the others come in.
///
/// # Errors
/// When one of `places` itself cannot be read.
pub fn find(places: &[PathBuf]) -> io::Result<Finds> {
    let mut finds = Finds::default();
    let mut files = 0;
    for (root, place) in places.iter().enumerate() {
        let root = u32::try_from(root).unwrap_or(u32::MAX);
        if std::fs::metadata(place)?.is_dir() {
            finds.folder(root, place, &mut files)?;
            continue;
        }
        let (mut file, _) = system::open_chosen(place)?;
        // A mailbox can be as large as a disk: it is not gone through to see that it is no calendar.
        if is_one(place.as_os_str()) || begins_like_one(&mut file)? {
            let own = Place {
                root: place.clone(),
                inside: PathBuf::new(),
            };
            finds.file(root, own, place, file);
        }
    }
    Ok(finds.of_what_stayed())
}

/// The same shelves in the same order, out of the files they were in.
///
/// # Errors
/// [`OpenError::Missing`] and [`OpenError::Changed`] when one is not what it was.
pub(crate) fn find_again(
    places: &[PathBuf],
    files: &[FileRecord],
) -> Result<Vec<Shelf>, OpenError> {
    let mut finds = Finds::default();
    for known in files {
        let place = usize::try_from(known.root).ok();
        let place = place.and_then(|root| places.get(root));
        let place = place.ok_or(OpenError::Missing)?;
        let inside = known.inside.path().ok_or(OpenError::Missing)?;
        let own = Place {
            root: place.clone(),
            inside: inside.clone(),
        };
        let file = own.open()?;
        if !known.print.is_untouched(&Print::of(&file)?) {
            return Err(OpenError::Changed);
        }
        let is_place = inside.as_os_str().is_empty();
        let named = if is_place { place } else { &inside };
        finds.file(known.root, own, named, file);
    }
    if finds.files.len() != files.len() {
        return Err(OpenError::Changed);
    }
    finds.unchanged()
}

/// Whether the first line that says something begins a calendar or a contact.
pub(crate) fn begins_like_one(file: &mut File) -> io::Result<bool> {
    let mut start = Vec::new();
    file.rewind()?;
    (&mut *file).take(4096).read_to_end(&mut start)?;
    file.rewind()?;
    let is_wide = start.starts_with(&[0xff, 0xfe]) || start.starts_with(&[0xfe, 0xff]);
    // Without the zeros of a wide one it is the same text.
    let mut text: Vec<u8> = start.into_iter().filter(|byte| *byte != 0).collect();
    for mark in [&[0xef, 0xbb, 0xbf][..], &[0xff, 0xfe], &[0xfe, 0xff]] {
        if is_wide || mark.len() == 3 {
            text = text.strip_prefix(mark).map(<[u8]>::to_vec).unwrap_or(text);
        }
    }
    let text = text.trim_ascii_start();
    Ok([&b"BEGIN:VCALENDAR"[..], b"BEGIN:VCARD"]
        .iter()
        .any(|begin| {
            text.get(..begin.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(begin))
        }))
}

/// Whether a file of this name should be a calendar or contacts.
pub(crate) fn is_one(name: &OsStr) -> bool {
    let end = Path::new(name).extension();
    end.is_some_and(|end| {
        ["ics", "ical", "ifb", "vcf", "vcard"]
            .iter()
            .any(|own| end.eq_ignore_ascii_case(own))
    })
}

impl Finds {
    fn folder(&mut self, number: u32, root: &Path, files: &mut usize) -> io::Result<()> {
        let mut next = vec![(PathBuf::new(), 0)];
        while let Some((inside, depth)) = next.pop() {
            let entries = std::fs::read_dir(root.join(&inside)).and_then(Iterator::collect);
            let mut entries: Vec<std::fs::DirEntry> = match entries {
                Ok(entries) => entries,
                Err(error) if depth == 0 => return Err(error),
                Err(_) => {
                    self.unreadable += 1;
                    continue;
                }
            };
            // Always in the same order.
            entries.sort_by_key(std::fs::DirEntry::file_name);
            let mut folders = Vec::new();
            for entry in entries {
                let name = entry.file_name();
                let path = inside.join(&name);
                let kind = entry.file_type();
                if kind.as_ref().is_ok_and(std::fs::FileType::is_dir) {
                    if depth == MOST_DEPTH {
                        self.rest += 1;
                    } else {
                        folders.push((path, depth + 1));
                    }
                    continue;
                }
                if !is_one(&name) {
                    continue;
                }
                if kind.is_ok_and(|kind| kind.is_symlink()) {
                    self.links += 1;
                    continue;
                }
                if *files == MOST_FILES {
                    self.rest += 1;
                    continue;
                }
                *files += 1;
                match system::open_inside(root, &path) {
                    Ok((file, _)) => {
                        let own = Place {
                            root: root.to_owned(),
                            inside: path.clone(),
                        };
                        self.file(number, own, &path, file);
                    }
                    Err(_) => self.unreadable += 1,
                }
            }
            next.extend(folders.into_iter().rev());
        }
        Ok(())
    }

    /// Goes through a file, which is at `place` in what was chosen as number `root`, and called `named`. It is closed again: there can be
    /// more of them than may be open.
    fn file(&mut self, root: u32, place: Place, named: &Path, file: File) {
        let name = named.file_stem().unwrap_or(named.as_os_str());
        let print = Print::of(&file);
        let found = Shelf::open_among(&name.to_string_lossy(), file, &mut self.left);
        match found.and_then(|found| Ok((found, print?))) {
            Ok((Some(mut found), print)) => {
                let inside = SavedPath::new(&place.inside);
                found.place = Some(place);
                found.put_away();
                self.shelves.push(found);
                self.files.push(FileRecord {
                    root,
                    inside,
                    is_message: false,
                    cut: None,
                    print,
                });
            }
            Ok((None, _)) | Err(_) => self.unreadable += 1,
        }
    }

    /// What was found, with each contact once, without the files that went or became others since they were gone through.
    fn of_what_stayed(mut self) -> Self {
        let lost: HashSet<usize> = self.once_each().into_iter().map(|(at, _)| at).collect();
        // Until here each shelf has the same place in the list as its file.
        let mut at = 0;
        self.shelves.retain(|_| {
            at += 1;
            !lost.contains(&(at - 1))
        });
        at = 0;
        self.files.retain(|_| {
            at += 1;
            !lost.contains(&(at - 1))
        });
        self.unreadable += lost.len() as u64;
        self.without_empty()
    }

    /// The same, when all files have to be what they were: the numbers of the items count on it.
    fn unchanged(mut self) -> Result<Vec<Shelf>, OpenError> {
        if let Some((_, error)) = self.once_each().into_iter().next() {
            return Err(match OpenError::from(error) {
                // It was read a moment ago.
                OpenError::Read(_) => OpenError::Changed,
                other => other,
            });
        }
        Ok(self.without_empty().shelves)
    }

    /// Without the files of contacts who are all in others.
    fn without_empty(mut self) -> Self {
        self.shelves.retain(|own| own.known == 0 || !own.is_empty());
        self
    }

    /// Takes contacts out that are in two files. They stay where fewer are: a group says more than the list of everybody. Says which shelves
    /// could not be read again, and why: those are as they were, and take nobody out of the others.
    fn once_each(&mut self) -> Vec<(usize, io::Error)> {
        let mut lost = Vec::new();
        let is_contacts = |own: &Shelf| own.kind() == ItemKind::Contacts;
        if self.shelves.iter().filter(|own| is_contacts(own)).count() < 2 {
            return lost;
        }
        let mut order: Vec<_> = (0..self.shelves.len()).collect();
        order.retain(|at| is_contacts(&self.shelves[*at]));
        order.sort_by_key(|at| self.shelves[*at].len());
        let mut seen: HashMap<[u8; 32], usize> = HashMap::new();
        for at in order {
            let own = &mut self.shelves[at];
            let sums = own.sums();
            own.put_away();
            let sums = match sums {
                Ok(sums) => sums,
                Err(error) => {
                    lost.push((at, error));
                    continue;
                }
            };
            let mut again = HashSet::new();
            for (item, sum) in sums {
                // Twice in the same file is what the file says.
                if *seen.entry(sum).or_insert(at) != at {
                    again.insert(item);
                }
            }
            let mut item = 0;
            own.index.groups.retain(|_| {
                item += 1;
                !again.contains(&(item - 1))
            });
            own.known = again.len() as u64;
        }
        lost
    }
}

impl Shelf {
    /// What tells each contact from others, with its number. Those that are too large to be read are left out.
    fn sums(&mut self) -> io::Result<Vec<(usize, [u8; 32])>> {
        self.wake()?;
        let mut sums = Vec::with_capacity(self.len());
        for item in 0..self.len() {
            let span = self.index.groups[item].spans[0];
            if span.length > my_mail_ical::MAX_BYTES as u64 {
                continue;
            }
            let mut text = Vec::new();
            self.take(span, &mut text)?;
            sums.push((item, Sha256::digest(text.trim_ascii()).into()));
        }
        Ok(sums)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const ANN: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ann Lee\r\nEND:VCARD\r\n";
    const BEN: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ben Fox\r\nEND:VCARD\r\n";
    const CEM: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Cem Kaya\r\nEND:VCARD\r\n";

    /// Three files that were gone through, the smallest first in the order in which contacts are compared.
    fn gone_through(root: &Path) -> Finds {
        let mut finds = Finds::default();
        for (name, cards) in [
            ("all.vcf", [ANN, BEN, CEM].concat()),
            ("crew.vcf", ANN.to_owned()),
            ("pair.vcf", [ANN, BEN].concat()),
        ] {
            fs::write(root.join(name), cards).unwrap();
            let inside = PathBuf::from(name);
            let (file, _) = system::open_inside(root, &inside).unwrap();
            let place = Place {
                root: root.to_owned(),
                inside: inside.clone(),
            };
            finds.file(0, place, &inside, file);
        }
        assert_eq!((finds.shelves.len(), finds.files.len()), (3, 3));
        finds
    }

    fn told(shelves: &[Shelf]) -> Vec<(&str, usize, u64)> {
        shelves
            .iter()
            .map(|own| (own.name(), own.len(), own.known()))
            .collect()
    }

    /// Another program does this to `crew.vcf` between the first look and the second.
    const MEANWHILE: [fn(&Path); 2] = [
        |path| fs::remove_file(path).unwrap(),
        |path| fs::write(path, [ANN, CEM].concat()).unwrap(),
    ];

    #[test]
    fn a_file_that_goes_or_changes_during_the_look_is_left_out_alone() {
        let root = tempfile::tempdir().unwrap();
        let finds = gone_through(root.path()).of_what_stayed();
        let all = [("all", 1, 2), ("crew", 1, 0), ("pair", 1, 1)];
        assert_eq!((told(&finds.shelves), finds.unreadable), (all.to_vec(), 0));

        for meanwhile in MEANWHILE {
            let finds = gone_through(root.path());
            meanwhile(&root.path().join("crew.vcf"));
            let finds = finds.of_what_stayed();
            // Who was in that one is still in the next: nobody is lost with it.
            let rest = [("all", 1, 2), ("pair", 2, 0)];
            assert_eq!((told(&finds.shelves), finds.unreadable), (rest.to_vec(), 1));
            assert_eq!(finds.files.len(), 2);
            // The same comes out of the files that are left.
            let again = find_again(&[root.path().to_owned()], &finds.files).unwrap();
            assert_eq!(told(&again), rest);
        }
    }

    #[test]
    fn nothing_comes_out_again_when_a_file_goes_or_changes_during_that() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(gone_through(root.path()).unchanged().unwrap().len(), 3);
        let errors = MEANWHILE.map(|meanwhile| {
            let finds = gone_through(root.path());
            meanwhile(&root.path().join("crew.vcf"));
            finds.unchanged().unwrap_err()
        });
        assert!(
            matches!(errors, [OpenError::Missing, OpenError::Changed]),
            "{errors:?}"
        );
    }
}
