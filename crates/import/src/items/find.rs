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

use super::{ItemKind, Shelf};
use crate::error::OpenError;
use crate::record::{FileRecord, Print, SavedPath};
use crate::system;

/// The most files that are gone through, and the most folders in one another.
const MOST_FILES: usize = 100_000;
const MOST_DEPTH: usize = 64;

/// What was found.
#[derive(Debug, Default)]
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
}

/// Looks for calendars and contacts in `places`: files, and folders with all that is in them. Other files are passed over; the look for mail
/// names them. A file that a person chose is read whatever it is called.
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
            finds.file(root, Path::new(""), place, file);
        }
    }
    finds.once_each()?;
    Ok(finds)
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
        let is_place = inside.as_os_str().is_empty();
        let (file, _) = if is_place {
            system::open_chosen(place)?
        } else {
            system::open_inside(place, &inside)?
        };
        if !known.print.is_untouched(&Print::of(&file)?) {
            return Err(OpenError::Changed);
        }
        let named = if is_place { place } else { &inside };
        finds.file(known.root, &inside, named, file);
    }
    if finds.files.len() != files.len() {
        return Err(OpenError::Changed);
    }
    finds.once_each()?;
    Ok(finds.shelves)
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
                    Ok((file, _)) => self.file(number, &path, &path, file),
                    Err(_) => self.unreadable += 1,
                }
            }
            next.extend(folders.into_iter().rev());
        }
        Ok(())
    }

    /// Opens a file: `inside` is where it is in the place number `root`, and `named` what it is called.
    fn file(&mut self, root: u32, inside: &Path, named: &Path, file: File) {
        let name = named.file_stem().unwrap_or(named.as_os_str());
        let print = Print::of(&file);
        match Shelf::open(&name.to_string_lossy(), file).and_then(|found| Ok((found, print?))) {
            Ok((Some(found), print)) => {
                self.shelves.push(found);
                self.files.push(FileRecord {
                    root,
                    inside: SavedPath::new(inside),
                    is_message: false,
                    cut: None,
                    print,
                });
            }
            Ok((None, _)) | Err(_) => self.unreadable += 1,
        }
    }

    /// Takes contacts out that are in two files. They stay where fewer are: a group says more than the list of everybody.
    fn once_each(&mut self) -> io::Result<()> {
        let is_contacts = |own: &Shelf| own.kind() == ItemKind::Contacts;
        if self.shelves.iter().filter(|own| is_contacts(own)).count() < 2 {
            return Ok(());
        }
        let mut order: Vec<_> = (0..self.shelves.len()).collect();
        order.retain(|at| is_contacts(&self.shelves[*at]));
        order.sort_by_key(|at| self.shelves[*at].len());
        let mut seen: HashMap<[u8; 32], usize> = HashMap::new();
        for at in order {
            let own = &mut self.shelves[at];
            let mut again = HashSet::new();
            for item in 0..own.len() {
                let mut text = Vec::new();
                let span = own.index.groups[item].spans[0];
                if span.length > my_mail_ical::MAX_BYTES as u64 {
                    continue;
                }
                own.take(span, &mut text)?;
                let sum: [u8; 32] = Sha256::digest(text.trim_ascii()).into();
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
        self.shelves.retain(|own| own.known == 0 || !own.is_empty());
        Ok(())
    }
}
