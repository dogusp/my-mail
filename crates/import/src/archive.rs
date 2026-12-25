//! Sources that are files of messages: `.mbox`, `.eml`, and folders of them as Thunderbird, Google Takeout and Apple
//! Mail save them.
//!
//! What a file is, its first bytes say, not its name. Everything here blocks.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use my_mail_compose::MessageIdHeader;
use my_mail_mime::{CrlfWriter, MAX_HEADER_BYTES, MboxError, MboxReader};
use my_mail_model::Timestamp;

use crate::account::Ledger;
use crate::damage::{Ending, Remains, Signs, breaks_off, is_torn_separator, search};
use crate::error::{OpenError, ReadError};
use crate::found::{
    Aside, AskedLabel, Entry, Folder, Found, Given, GivenItem, Key, Labels, Loss, Losses, Means,
    Message, Question, Role, What, Why,
};
use crate::header::{Marks, Own, begins_like_mail, fields, is_mail};
use crate::labels::{self, Doubts};
use crate::record::{FileRecord, Note, Print, SavedPath, Sign, Stamp};
use crate::shelves::{ItemNow, Shelves};
use crate::system;
use crate::tree::{Node, TOP, Tree};
use crate::window::Window;

/// Messages handed over at once, and how often it is said how far the look is.
const TOGETHER: usize = 500;
const PROGRESS: Duration = Duration::from_millis(100);
/// Files of one source, and folders in each other on the disk.
const MAX_FILES: usize = 1_000_000;
const MAX_DEPTH: usize = 64;
/// Weak signs of damage that are noted.
const MAX_NOTES: usize = 1000;
/// The empty line after a message is counted in its length, or not.
const NEAR: u64 = 2;
/// Empty lines before the first message of a file.
const MAX_EMPTY: u64 = 1024 * 1024;
/// A line is looked at in pieces of this size.
const PIECE: u64 = 8 * 1024;
/// The mark Windows puts before a text in UTF-8.
const MARK: &[u8] = b"\xef\xbb\xbf";

/// What the caller says when it has heard enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Enough;

/// Why a look ended before its end.
#[derive(Debug)]
pub(crate) enum End {
    Enough,
    Failed(OpenError),
}

impl From<Enough> for End {
    fn from(_: Enough) -> Self {
        Self::Enough
    }
}

impl<E: Into<OpenError>> From<E> for End {
    fn from(error: E) -> Self {
        Self::Failed(error.into())
    }
}

/// Who hears what is found.
pub(crate) type Tell<'a> = &'a mut dyn FnMut(Found) -> Result<(), Enough>;

/// What the first bytes of a file say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Is {
    /// Messages, from this place on.
    Mbox(u64),
    /// One message, from this place on.
    Message(u64),
    /// An Outlook file.
    Outlook,
    /// Nothing is in it.
    Empty,
    /// No mail begins it, but there is some in it, as is left when the beginning is destroyed.
    Damaged(Remains),
    /// Something else.
    Other,
}

/// Whether the file is several packed into one, as Google hands its Takeout over.
pub(crate) fn is_packed(mut file: &File) -> io::Result<bool> {
    // `ustar` stands at the end of the first header of a tar file, the others begin with their mark.
    const TAR: std::ops::Range<usize> = 257..262;
    const MARKS: [&[u8]; 9] = [
        b"PK\x03\x04",
        b"PK\x05\x06",
        b"PK\x07\x08",
        b"\x1f\x8b",
        b"7z\xbc\xaf\x27\x1c",
        b"Rar!\x1a\x07",
        b"BZh",
        b"\xfd7zXZ\x00",
        b"\x28\xb5\x2f\xfd",
    ];
    let mut start = Vec::new();
    file.seek(SeekFrom::Start(0))?;
    file.take(TAR.end as u64).read_to_end(&mut start)?;
    let is_marked = MARKS.iter().any(|mark| start.starts_with(mark));
    Ok(is_marked || start.get(TAR).is_some_and(|mark| mark == b"ustar"))
}

/// Says what a file is: by its beginning, and if that is no mail, by all of it.
pub(crate) fn sniff(file: &File, stop: &AtomicBool) -> io::Result<Is> {
    let is = sniff_beginning(file, stop)?;
    if is != Is::Other {
        return Ok(is);
    }
    let remains = search(&mut Window::new(file, 0, stop)?)?;
    Ok(remains.map_or(is, Is::Damaged))
}

fn sniff_beginning(file: &File, stop: &AtomicBool) -> io::Result<Is> {
    let mut window = Window::new(file, 0, stop)?;
    let mut line = Vec::new();
    let mut at = 0;
    loop {
        line.clear();
        (&mut window).take(PIECE).read_until(b'\n', &mut line)?;
        if line.is_empty() {
            return Ok(Is::Empty);
        }
        if !line.trim_ascii().is_empty() {
            break;
        }
        at += line.len() as u64;
        if at > MAX_EMPTY {
            return Ok(Is::Other);
        }
    }
    if line.starts_with(b"!BDN") && at == 0 {
        return Ok(Is::Outlook);
    }
    let start = if at == 0 && line.starts_with(MARK) {
        MARK.len()
    } else {
        0
    };
    at += start as u64;
    if line[start..].starts_with(b"From ") {
        // A text can begin with this word. What follows a real one is a header; for a message without one the time
        // in the line has to do.
        let is_time =
            |word: &[u8]| word.first().is_some_and(u8::is_ascii_digit) && word.contains(&b':');
        let has_time = line[start..].split(u8::is_ascii_whitespace).any(is_time);
        line.clear();
        (&mut window).take(PIECE).read_until(b'\n', &mut line)?;
        let name = line.iter().take_while(|byte| **byte != b':');
        let is_field = line.contains(&b':') && name.clone().all(u8::is_ascii_graphic);
        // UUCP puts a second one there.
        let is_empty = line.trim_ascii().is_empty() || line.starts_with(b">From ");
        let is_mbox = has_time && is_empty || is_field && name.count() > 0;
        return Ok(if is_mbox { Is::Mbox(at) } else { Is::Other });
    }
    if is_torn_separator(&line[start..]) {
        // `From:mara@example.com Mon Mar  3 …` looks like a field.
        return Ok(Is::Other);
    }
    // Empty lines before it belong to the message.
    let start = start as u64;
    let is_message = is_mail(&head(file, start)?.bytes);
    Ok(if is_message {
        Is::Message(start)
    } else {
        Is::Other
    })
}

/// The header of a message that begins at `start`, as far as it is read at all.
fn head(mut file: &File, start: u64) -> io::Result<Head> {
    file.seek(SeekFrom::Start(start))?;
    let mut head = Head::default();
    let mut buffer = [0; 16 * 1024];
    while !head.is_whole {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        head.add(&buffer[..count]);
    }
    Ok(head)
}

/// The beginning of what stands at a place in an mbox file.
fn line_at(mut file: &File, at: u64) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(at))?;
    let mut bytes = Vec::new();
    file.take(PIECE).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn length_of_line(bytes: &[u8]) -> u64 {
    let end = bytes.iter().position(|byte| *byte == b'\n');
    end.map_or(bytes.len(), |end| end + 1) as u64
}

/// Whether what begins here looks like a message and is none: a line `From …` with no header after it, as it is in a
/// text whose lines nobody marked.
fn is_split(bytes: &[u8]) -> bool {
    let mut lines = bytes.splitn(2, |byte| *byte == b'\n');
    let is_line = lines.next().is_some_and(|line| line.starts_with(b"From "));
    is_line && !begins_like_mail(lines.next().unwrap_or_default())
}

/// Whether the message at `at`, of which `size` bytes were read, says that it is longer.
fn has_next_in_it(file: &File, at: u64, size: u64) -> io::Result<bool> {
    let header = head(file, at + length_of_line(&line_at(file, at)?))?;
    let text = size.saturating_sub(header.bytes.len() as u64);
    Ok(length_in(&header).is_some_and(|length| length > text.saturating_add(NEAR)))
}

/// The length of its text by the header itself.
fn length_in(header: &Head) -> Option<u64> {
    let (_, value) = fields(&header.bytes).find(|(name, _)| name == "content-length")?;
    std::str::from_utf8(value).ok()?.trim().parse().ok()
}

/// How the message ends whose header begins at `start`, the last one of its file.
fn ending(file: &File, start: u64, stop: &AtomicBool) -> io::Result<Ending> {
    let head = head(file, start)?;
    if !head.is_whole {
        return Ok(Ending {
            is_header_open: true,
            is_line_open: !head.bytes.ends_with(b"\n"),
            ..Ending::default()
        });
    }
    let mut text = Window::new(file, start + head.bytes.len() as u64, stop)?;
    let fields = fields(&head.bytes).map(|(name, value)| (name, value.to_vec()));
    Ending::of(fields, &mut text)
}

/// How the messages of an mbox file end, to know what is usual there.
#[derive(Default)]
struct Ends {
    last: Option<LastOne>,
    /// Whether that is so for all before it.
    are_all_apart: bool,
    are_all_right: bool,
    count: u64,
    /// Whether a header ended with the message, and another came.
    is_header_open: bool,
}

/// The message that was read last.
struct LastOne {
    /// Where it begins.
    at: u64,
    /// Whether an empty line is after it, if another comes.
    is_apart: bool,
    /// Whether its length is right.
    is_right: bool,
    is_header_open: bool,
}

impl Ends {
    /// A message that begins at `at` was read, and `signs` are those behind it.
    fn add(&mut self, at: u64, signs: &Signs, header: &Head, size: u64) {
        if let Some(last) = &self.last {
            let is_first = self.count == 0;
            self.are_all_apart = last.is_apart && (is_first || self.are_all_apart);
            self.are_all_right = last.is_right && (is_first || self.are_all_right);
            self.count += 1;
            self.is_header_open |= last.is_header_open;
        }
        let text = size.saturating_sub(header.bytes.len() as u64);
        let is_right = length_in(header).is_some_and(|length| length.abs_diff(text) <= NEAR);
        self.last = Some(LastOne {
            at,
            is_apart: signs.is_after_empty(),
            is_right,
            is_header_open: !header.is_whole && begins_like_mail(&header.bytes),
        });
    }

    /// Whether the last one is cut off, and where it begins. What says so alone is only noted.
    fn last_cut(
        &self,
        mut file: &File,
        stop: &AtomicBool,
        mut note: impl FnMut(Option<u64>, Sign),
    ) -> io::Result<Option<u64>> {
        let Some(LastOne { at: last, .. }) = self.last else {
            return Ok(None);
        };
        let start = last + length_of_line(&line_at(file, last)?);
        let ending = ending(file, start, stop)?;
        if ending.is_cut(self.count > 1 && self.are_all_right) {
            return Ok(Some(last));
        }
        let size = file.seek(SeekFrom::End(0))?;
        let end = line_at(file, size.saturating_sub(4))?;
        let has_empty = end.ends_with(b"\n\n") || end.ends_with(b"\n\r\n");
        for (is_there, sign) in [
            (ending.is_header_open, Sign::OpenHeader),
            (ending.is_line_open, Sign::OpenLine),
            (ending.are_parts_open, Sign::OpenParts),
            (ending.missing > 0, Sign::Short),
            (
                self.count > 0 && self.are_all_apart && !has_empty,
                Sign::NoEmptyLine,
            ),
        ] {
            if is_there {
                note(Some(last), sign);
            }
        }
        Ok(None)
    }
}

/// The number of the message that was written to `out`, and whether it has a `Date` line. The file stands at the beginning afterwards.
pub(crate) fn number_of(mut out: &File) -> io::Result<(Option<MessageIdHeader>, bool)> {
    let header = head(out, 0)?.bytes;
    out.rewind()?;
    let has_date_line = has_date_line(&header);
    Ok((Own::read(header).number, has_date_line))
}

fn has_date_line(header: &[u8]) -> bool {
    fields(header).any(|(name, _)| name == "date")
}

/// Keeps the header of what is written to it.
#[derive(Default)]
struct Head {
    bytes: Vec<u8>,
    is_whole: bool,
}

impl Head {
    fn clear(&mut self) {
        self.bytes.clear();
        self.is_whole = false;
    }

    fn add(&mut self, bytes: &[u8]) {
        if self.is_whole {
            return;
        }
        // The empty line can be in two pieces.
        let from = self.bytes.len().saturating_sub(3);
        let room = MAX_HEADER_BYTES - self.bytes.len();
        self.bytes
            .extend_from_slice(&bytes[..bytes.len().min(room)]);
        let end = end_of_header(&self.bytes, from);
        if let Some(end) = end {
            self.bytes.truncate(end);
        }
        self.is_whole = end.is_some() || self.bytes.len() == MAX_HEADER_BYTES;
    }
}

impl Write for Head {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.add(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Where the empty line after the header ends, looked for from `from` on.
fn end_of_header(bytes: &[u8], from: usize) -> Option<usize> {
    for empty in [&b"\n"[..], b"\r\n"] {
        if bytes.starts_with(empty) {
            return Some(empty.len());
        }
    }
    let rest = &bytes[from..];
    let mut lines = rest.iter().enumerate().filter(|(_, byte)| **byte == b'\n');
    lines.find_map(|(at, _)| {
        let after = &rest[at + 1..];
        let length = [&b"\n"[..], b"\r\n"]
            .into_iter()
            .find(|empty| after.starts_with(empty))?
            .len();
        Some(from + at + 1 + length)
    })
}

/// The date of a message: when it came, by the line before it or by its header; when it was sent; and when it was
/// put into the file, which is all the line says if nobody is named in it (Thunderbird writes it so).
fn date_of(
    line: Option<(&str, Option<Timestamp>)>,
    own: impl FnOnce() -> Own,
) -> Option<Timestamp> {
    let (sender, date) = line.unwrap_or_default();
    // Programs that do not know write the beginning of 1970.
    let date = date.filter(|date| date.unix_millis() > 0);
    match date {
        Some(date) if !sender.is_empty() => Some(date),
        _ => own().date().or(date),
    }
}

/// A file that was found on the disk.
struct Listed {
    root: u32,
    /// Its path in that; empty when it is what was chosen.
    inside: PathBuf,
    /// The folder it is in.
    folder: Node,
    /// Whether that folder is there for this file, as Apple Mail has it.
    is_folder: bool,
    /// Whether a file beside it says that it is a folder of Thunderbird, even if nothing is in it.
    has_index: bool,
    size: u64,
}

/// See the module.
pub(crate) struct Archive {
    roots: Vec<PathBuf>,
    files: Vec<FileRecord>,
    /// The most bytes of a message.
    most: u64,
    /// What Gmail's labels mean, as the person says.
    answers: Labels,
    /// The weak signs of damage of the last look.
    notes: Vec<Note>,
    /// The most files there can be.
    most_files: usize,
    /// The file that was read last, and how it was then.
    open: Option<(u32, File, Stamp)>,
    /// The files that are calendars or contacts.
    shelves: Shelves,
}

impl Archive {
    pub(crate) const fn new(
        roots: Vec<PathBuf>,
        files: Vec<FileRecord>,
        most: u64,
        answers: Labels,
    ) -> Self {
        Self {
            roots,
            files,
            most,
            answers,
            notes: Vec::new(),
            most_files: MAX_FILES,
            open: None,
            shelves: Shelves::known(Vec::new()),
        }
    }

    /// Those of an import that goes on, with its calendars and contacts.
    pub(crate) fn with_shelves(mut self, files: Vec<FileRecord>) -> Self {
        self.shelves = Shelves::known(files);
        self
    }

    pub(crate) fn shelves(&self) -> Vec<FileRecord> {
        self.shelves.files()
    }

    /// Whether the calendars and contacts are still what they were.
    pub(crate) fn open_shelves(&mut self) -> Result<(), OpenError> {
        self.shelves.open_again(&self.roots)
    }

    pub(crate) fn read_item(
        &mut self,
        number: u32,
        at: u64,
        now: &ItemNow,
    ) -> Result<GivenItem, ReadError> {
        self.shelves.read(&self.roots, number, at, now)
    }

    pub(crate) fn roots(&self) -> Vec<SavedPath> {
        self.roots.iter().map(|root| SavedPath::new(root)).collect()
    }

    pub(crate) fn notes(&self) -> Vec<Note> {
        self.notes.clone()
    }

    pub(crate) fn answers(&self) -> Labels {
        self.answers.clone()
    }

    pub(crate) fn files(&self) -> Vec<FileRecord> {
        self.files.clone()
    }

    /// Goes through everything once.
    pub(crate) fn look(&mut self, stop: &AtomicBool, tell: Tell<'_>) -> Result<Losses, End> {
        self.files.clear();
        self.open = None;
        let mut look = Look {
            tree: Tree::default(),
            ledger: Ledger::default(),
            answers: self.answers.clone(),
            tell,
            waiting: Vec::new(),
            done: 0,
            of: 0,
            told: Instant::now(),
            guessed: HashMap::new(),
            notes: Vec::new(),
            stop,
        };
        self.shelves
            .look(&self.roots, &mut look.ledger, &mut *look.tell)?;
        let listed = self.list(&mut look)?;
        look.of = listed.iter().map(|file| file.size).sum();
        for file in listed {
            self.look_at(&file, &mut look)?;
        }
        look.hand_over()?;
        look.ask_about_names();
        let too_many = look.tree.too_many();
        if too_many > 0 {
            look.left_out(What::Folders, Some(too_many), None);
        }
        let (done, of) = (look.done, look.of);
        (look.tell)(Found::Progress { done, of })?;
        let (losses, notes) = (look.ledger.close(), look.notes);
        self.notes = notes;
        Ok(losses)
    }

    /// Which files there are.
    fn list(&self, look: &mut Look<'_, '_>) -> Result<Vec<Listed>, End> {
        let mut listed = Vec::new();
        let shelves = self.shelves.paths();
        let is_one = self.roots.len() == 1;
        for (index, root) in self.roots.iter().enumerate() {
            let index = u32::try_from(index).unwrap_or(u32::MAX);
            // The person chose it: a link is what it leads to.
            let metadata = std::fs::metadata(root)?;
            let name = root.file_name().unwrap_or_default();
            if metadata.is_dir() {
                let folder = if is_one { TOP } else { look.folder(TOP, name) };
                self.list_folder((root, index), folder, &shelves, look, &mut listed)?;
                continue;
            }
            if shelves.contains(&(index, PathBuf::new())) {
                continue;
            }
            look.ledger.saw(1);
            listed.push(Listed {
                root: index,
                inside: PathBuf::new(),
                folder: TOP,
                is_folder: is_one,
                has_index: true,
                size: metadata.len(),
            });
        }
        Ok(listed)
    }

    fn list_folder(
        &self,
        (root, index): (&Path, u32),
        top: Node,
        shelves: &HashSet<(u32, PathBuf)>,
        look: &mut Look<'_, '_>,
        listed: &mut Vec<Listed>,
    ) -> Result<(), End> {
        let mut next = vec![(PathBuf::new(), top, 0)];
        while let Some((inside, folder, depth)) = next.pop() {
            if look.stop.load(Ordering::Relaxed) {
                return Err(End::Enough);
            }
            let entries = std::fs::read_dir(root.join(&inside)).and_then(Iterator::collect);
            let mut entries: Vec<std::fs::DirEntry> = match entries {
                Ok(entries) => entries,
                Err(error) if depth == 0 => return Err(error.into()),
                Err(_) => {
                    look.ledger.saw(1);
                    look.left_out(What::Unreadable, Some(1), inside.file_name());
                    continue;
                }
            };
            // Always in the same order.
            entries.sort_by_key(std::fs::DirEntry::file_name);
            let has_mbox_name = strip(inside.file_name().unwrap_or(root.as_os_str()), &[".mbox"]);
            let names = entries.iter().map(std::fs::DirEntry::file_name);
            let names = names.collect::<HashSet<_>>();
            let mut folders = Vec::new();
            for entry in entries {
                let name = entry.file_name();
                let path = inside.join(&name);
                let kind = entry.file_type();
                if kind.as_ref().is_ok_and(std::fs::FileType::is_dir) {
                    if depth == MAX_DEPTH {
                        look.left_out(What::Rest, None, Some(&name));
                        continue;
                    }
                    folders.push((path, look.folder(folder, &name), depth + 1));
                    continue;
                }
                // Somebody else tells of it.
                if !shelves.is_empty() && shelves.contains(&(index, path.clone())) {
                    continue;
                }
                look.ledger.saw(1);
                let Ok(kind) = kind else {
                    look.left_out(What::Unreadable, Some(1), Some(&name));
                    continue;
                };
                let size = entry.metadata().map_or(0, |metadata| metadata.len());
                if kind.is_symlink() {
                    look.left_out(What::Links, Some(1), Some(&name));
                } else if !kind.is_file() {
                    // A pipe, for example: whoever opens it waits.
                    look.left_out(What::Files, Some(1), Some(&name));
                } else if is_copy(&inside, &name) {
                    look.left_out_file(What::Aside(Aside::SearchCopy), &name, size);
                } else {
                    if listed.len() == self.most_files {
                        look.left_out(What::Rest, Some(1), None);
                        look.left_out(What::Rest, None, None);
                        return Ok(());
                    }
                    let mut index_name = name.clone();
                    index_name.push(".msf");
                    listed.push(Listed {
                        root: index,
                        folder,
                        is_folder: name == "mbox" && has_mbox_name.is_some(),
                        has_index: names.contains(&index_name) || strip(&name, MBOX).is_some(),
                        size,
                        inside: path,
                    });
                }
            }
            // The first one is next.
            next.extend(folders.into_iter().rev());
        }
        Ok(())
    }

    fn path(&self, root: u32) -> Option<&Path> {
        let root = usize::try_from(root).ok()?;
        self.roots.get(root).map(PathBuf::as_path)
    }

    fn open(&self, root: u32, inside: &Path) -> Result<(File, Stamp), OpenError> {
        let root = self.path(root).ok_or(OpenError::Missing)?;
        let (file, metadata) = if inside.as_os_str().is_empty() {
            system::open_chosen(root)?
        } else {
            system::open_inside(root, inside)?
        };
        Ok((file, Stamp::of(&metadata)))
    }

    /// Goes through one file.
    fn look_at(&mut self, listed: &Listed, look: &mut Look<'_, '_>) -> Result<(), End> {
        let is_chosen = listed.inside.as_os_str().is_empty();
        let path = match self.path(listed.root) {
            Some(root) if is_chosen => root,
            _ => &listed.inside,
        };
        let name = path.file_name().unwrap_or_default().to_owned();
        let opened = self
            .open(listed.root, &listed.inside)
            .and_then(|(file, stamp)| {
                let is = sniff(&file, look.stop)?;
                Ok((file, stamp, is))
            });
        let (file, stamp, is) = match opened {
            Ok(opened) => opened,
            Err(_) if look.stop.load(Ordering::Relaxed) => return Err(End::Enough),
            Err(error) if is_chosen => return Err(error.into()),
            Err(_) => {
                look.done += listed.size;
                look.left_out_file(What::Unreadable, &name, listed.size);
                return Ok(());
            }
        };
        let place = Place {
            file: u32::try_from(self.files.len()).unwrap_or(u32::MAX),
            base: look.done,
        };
        let mut cut = None;
        let is_message = match is {
            Is::Mbox(start) | Is::Damaged(Remains::Mbox(start)) => {
                look.ledger.is_mailbox();
                let folder = look.folder_of_file(listed, &name);
                let is_damaged = matches!(is, Is::Damaged(_));
                cut = look.mbox(&file, start, place, folder, is_damaged)?;
                false
            }
            Is::Damaged(Remains::Header) => {
                look.left_out_file(What::Damaged, &name, listed.size);
                look.done += listed.size;
                return Ok(());
            }
            Is::Message(start) => {
                let date = date_of(None, || {
                    Own::read(
                        head(&file, start)
                            .map(|head| head.bytes)
                            .unwrap_or_default(),
                    )
                });
                let size = stamp.size().saturating_sub(start);
                let key = Key {
                    file: place.file,
                    at: start,
                };
                look.message(listed.folder, key, date, size)?;
                true
            }
            Is::Empty if listed.has_index => {
                look.ledger.is_mailbox();
                let folder = look.folder_of_file(listed, &name);
                look.tell_folder(folder)?;
                false
            }
            Is::Outlook => {
                look.left_out_file(What::Outlook, &name, listed.size);
                look.done += listed.size;
                return Ok(());
            }
            Is::Empty | Is::Other => {
                let what = aside(&name).map_or(What::Files, What::Aside);
                look.left_out_file(what, &name, listed.size);
                look.done += listed.size;
                return Ok(());
            }
        };
        let print = Print::of(&file)?;
        if Stamp::of(&file.metadata()?) != stamp {
            return Err(OpenError::Changed.into());
        }
        look.done = place.base + listed.size;
        self.files.push(FileRecord {
            root: listed.root,
            inside: SavedPath::new(&listed.inside),
            is_message,
            cut,
            print,
        });
        look.progress()?;
        Ok(())
    }

    /// Whether every file is still the one that was looked at.
    pub(crate) fn check(&self) -> Result<(), OpenError> {
        for file in &self.files {
            self.open_same(file)?;
        }
        Ok(())
    }

    fn open_same(&self, record: &FileRecord) -> Result<(File, Stamp), OpenError> {
        let inside = record.inside.path().ok_or(OpenError::Missing)?;
        let (file, stamp) = self.open(record.root, &inside)?;
        if stamp.size() != record.print.size || !record.print.is_untouched(&Print::of(&file)?) {
            return Err(OpenError::Changed);
        }
        Ok((file, stamp))
    }

    /// Writes a message to `out`, which is emptied before and stands at the beginning afterwards.
    pub(crate) fn read(
        &mut self,
        key: Key,
        out: &File,
        stop: &AtomicBool,
    ) -> Result<Given, ReadError> {
        let index = usize::try_from(key.file).ok();
        let record = index.and_then(|index| self.files.get(index));
        let record = record.ok_or(ReadError::Damaged)?.clone();
        let (file, stamp) = match self.open.take() {
            Some((index, file, stamp)) if index == key.file => (file, stamp),
            _ => self.open_same(&record)?,
        };
        let result = self.write(&file, stamp, &record, key.at, out, stop);
        // Whatever came of it is of no use if somebody wrote into the file meanwhile.
        let now = Stamp::of(&file.metadata().map_err(OpenError::from)?);
        if now != stamp {
            let print = Print::of(&file).map_err(OpenError::from)?;
            if !record.print.has_same_content(&print) {
                return Err(OpenError::Changed.into());
            }
        }
        if let Err(ReadError::Damaged) = &result {
            // One bad place, or a disk that is gone?
            self.open_same(&record)?;
        }
        self.open = Some((key.file, file, now));
        result
    }

    fn write(
        &self,
        file: &File,
        stamp: Stamp,
        record: &FileRecord,
        at: u64,
        mut out: &File,
        stop: &AtomicBool,
    ) -> Result<Given, ReadError> {
        out.set_len(0).map_err(ReadError::Output)?;
        out.rewind().map_err(ReadError::Output)?;
        let mut limited = Limited {
            out: BufWriter::with_capacity(64 * 1024, out),
            left: self.most,
            size: 0,
            is_over: false,
        };
        let mut window = Window::new(file, at, stop).map_err(|_| ReadError::Damaged)?;
        let (next, signs) = (window.last_line(), window.signs());
        let mut line = None;
        let (mut is_uncertain, mut text) = (false, 0);
        let mut lines = CrlfWriter::new(&mut limited);
        let written = if record.is_message {
            copy(&mut window, &mut lines)
        } else {
            let start = window.fill_buf().map_err(|_| ReadError::Damaged)?;
            if !start.starts_with(b"From ") {
                // The checksum fits, but no message begins here.
                return Err(OpenError::Changed.into());
            }
            let entry = MboxReader::new(window).and_then(|mut mbox| mbox.read_message(&mut lines));
            entry.map(|entry| {
                if let Some(entry) = entry {
                    is_uncertain = entry.is_uncertain;
                    text = entry.size;
                    line = Some((entry.sender, entry.date));
                }
            })
        };
        let written = written.and_then(|()| limited.out.flush().map_err(MboxError::Write));
        match written {
            Ok(()) => {}
            Err(_) if limited.is_over => return Err(ReadError::TooLarge),
            Err(MboxError::Write(error)) => return Err(ReadError::Output(error)),
            Err(_) => return Err(ReadError::Damaged),
        }
        let size = limited.size;
        drop(limited);
        let header = head(out, 0).map_err(ReadError::Output)?.bytes;
        out.rewind().map_err(ReadError::Output)?;

        if is_uncertain {
            // A line `From …` with a field after it, in a text whose lines nobody marked, is no reason to doubt where the
            // message ends. A length that has the next message in it is one.
            is_uncertain = has_next_in_it(file, at, text).map_err(|_| ReadError::Damaged)?;
        }
        let mut marks = Marks::read(&header, &self.answers);
        if !record.is_message {
            marks.read_at_the_end(&header);
            // A line `From …` in a text looks like the beginning of a message if nobody marked it.
            let next = next.load(Ordering::Relaxed);
            let after = (next > at && next < stamp.size())
                .then(|| line_at(file, next))
                .transpose()
                .map_err(|_| ReadError::Damaged)?
                .unwrap_or_default();
            is_uncertain |= !begins_like_mail(&header) || signs.has_torn() || is_split(&after);
        }
        let is_cut = if record.is_message {
            let ending = ending(file, at, stop).map_err(|_| ReadError::Damaged)?;
            ending.is_cut(false)
        } else {
            // Only the look saw the other messages.
            record.cut == Some(at)
        };
        let has_date_line = has_date_line(&header);
        let own = Own::read(header);
        let number = own.number.clone();
        let line = line.as_ref().map(|(sender, date)| (sender.as_str(), *date));
        let date = date_of(line, || own);
        let missing = [
            (date.is_none(), Why::Date),
            (is_uncertain, Why::End),
            (signs.has_hole(), Why::Hole),
            (is_cut, Why::Cut),
        ];
        let missing = missing.into_iter().filter(|(is_missing, _)| *is_missing);
        let message = Message {
            date: date.unwrap_or_else(|| Timestamp::from(stamp.changed())),
            number,
            size,
            state: marks.state,
            also_in: marks.sense.others(&marks.labels).cloned().collect(),
            has_date_line,
        };
        let losses = missing.map(|(_, what)| Loss { what, name: None }).collect();
        Ok(Given::new(message, losses))
    }
}

/// Copies everything, and says which side failed.
fn copy(from: &mut impl BufRead, to: &mut impl Write) -> Result<(), MboxError> {
    loop {
        let piece = match from.fill_buf() {
            Ok(piece) => piece,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(MboxError::Read(error)),
        };
        let count = piece.len();
        if count == 0 {
            return Ok(());
        }
        to.write_all(piece).map_err(MboxError::Write)?;
        from.consume(count);
    }
}

/// Lets so many bytes through and no more.
struct Limited<W> {
    out: W,
    left: u64,
    size: u64,
    is_over: bool,
}

impl<W: Write> Write for Limited<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.left {
            self.is_over = true;
            return Err(io::Error::other("a limit was reached"));
        }
        let count = self.out.write(bytes)?;
        self.left -= count as u64;
        self.size += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Where the messages of a file are counted from.
#[derive(Clone, Copy)]
struct Place {
    file: u32,
    /// What was done before it.
    base: u64,
}

/// A first look that is going on.
struct Look<'a, 't> {
    tree: Tree,
    ledger: Ledger,
    answers: Labels,
    tell: Tell<'t>,
    /// Messages not told yet.
    waiting: Vec<Entry>,
    done: u64,
    of: u64,
    told: Instant,
    /// Folders that by their name alone may be those of deleted mail or junk: the name, what it probably means, and how
    /// many messages are in them.
    guessed: HashMap<Node, (String, Means, u64)>,
    notes: Vec<Note>,
    stop: &'a AtomicBool,
}

impl Look<'_, '_> {
    /// The folder that a folder on the disk is.
    fn folder(&mut self, parent: Node, name: &OsStr) -> Node {
        let bare = strip(name, &[".sbd", ".mbox"]);
        let shown = bare.unwrap_or_else(|| system::name(name));
        // `X.sbd` belongs to the file `X`, and `X.mbox` to a folder `X`.
        let exact = match strip_bytes(name.as_encoded_bytes(), &[".sbd", ".mbox"]) {
            Some(bare) => bare,
            None => name.as_encoded_bytes(),
        };
        let (role, guess) = role(&shown, &self.answers);
        let role = role.or_else(|| self.tree.passed_on(parent));
        let node = self.tree.node(parent, exact, &shown, role);
        self.guess(node, shown, guess);
        node
    }

    /// The folder for the messages of a file.
    fn folder_of_file(&mut self, listed: &Listed, name: &OsStr) -> Node {
        // One message with the line of an mbox file before it.
        if strip(name, &[".eml"]).is_some() {
            return listed.folder;
        }
        if listed.is_folder {
            return self.tree.with_file(listed.folder);
        }
        let shown = strip(name, MBOX).unwrap_or_else(|| system::name(name));
        let exact = strip_bytes(name.as_encoded_bytes(), MBOX);
        let exact = exact.unwrap_or(name.as_encoded_bytes());
        let (role, guess) = role(&shown, &self.answers);
        let role = role.or_else(|| self.tree.passed_on(listed.folder));
        let node = self.tree.node_of_file(listed.folder, exact, &shown, role);
        self.guess(node, shown, guess);
        node
    }

    fn guess(&mut self, node: Node, name: String, guess: Option<Means>) {
        if let Some(means) = guess {
            self.guessed.entry(node).or_insert((name, means, 0));
        }
    }

    /// Asks what the folders are for whose names leave it open, if there is mail in them.
    fn ask_about_names(&mut self) {
        let guessed = std::mem::take(&mut self.guessed).into_values();
        for (label, guess, count) in guessed.filter(|(_, _, count)| *count > 0) {
            self.ledger.ask(Question {
                labels: vec![AskedLabel {
                    label,
                    count,
                    guess: Some(guess),
                }],
                are_all: true,
            });
        }
    }

    fn tell_folder(&mut self, folder: Node) -> Result<crate::FolderId, End> {
        let mut told = Vec::new();
        let id = self
            .tree
            .tell(folder, &mut |folder: Folder| told.push(folder));
        for folder in told {
            (self.tell)(Found::Folder(folder))?;
        }
        Ok(id)
    }

    fn message(
        &mut self,
        folder: Node,
        key: Key,
        date: Option<Timestamp>,
        size: u64,
    ) -> Result<(), End> {
        if !self.guessed.is_empty() {
            let mut at = Some(folder);
            while let Some(node) = at {
                if let Some((_, _, count)) = self.guessed.get_mut(&node) {
                    *count += 1;
                }
                at = self.tree.parent(node);
            }
        }
        let folder = self.tell_folder(folder)?;
        self.ledger.gave(1);
        self.waiting.push(Entry {
            key,
            folder,
            date,
            size,
        });
        if self.waiting.len() == TOGETHER {
            self.hand_over()?;
        }
        Ok(())
    }

    fn hand_over(&mut self) -> Result<(), End> {
        if !self.waiting.is_empty() {
            (self.tell)(Found::Messages(std::mem::take(&mut self.waiting)))?;
        }
        Ok(())
    }

    /// Something that is in no folder yet is not brought in.
    fn left_out(&mut self, what: What, count: Option<u64>, name: Option<&OsStr>) {
        let name = name.map(system::name);
        let name = name.as_deref().map(|name| (name, None));
        self.ledger.left_out(what, count, None, name);
    }

    fn left_out_file(&mut self, what: What, name: &OsStr, size: u64) {
        let name = system::name(name);
        self.ledger
            .left_out(what, Some(1), None, Some((&name, Some(size))));
    }

    fn progress(&mut self) -> Result<(), End> {
        if self.told.elapsed() >= PROGRESS {
            self.told = Instant::now();
            let (done, of) = (self.done, self.of);
            (self.tell)(Found::Progress { done, of })?;
        }
        Ok(())
    }

    /// Goes through a file of messages. If it is damaged, `start` is where the first one is that can be found. Gives where
    /// the last one begins if it is cut off.
    fn mbox(
        &mut self,
        file: &File,
        start: u64,
        place: Place,
        folder: Node,
        is_damaged: bool,
    ) -> Result<Option<u64>, End> {
        let window = Window::new(file, start, self.stop)?;
        let (next, signs) = (window.last_line(), window.signs());
        let failed = |error, stop: &AtomicBool| match error {
            _ if stop.load(Ordering::Relaxed) => End::Enough,
            MboxError::Read(error) | MboxError::Write(error) => End::from(error),
            // The first line was seen a moment ago.
            _ => End::from(OpenError::Changed),
        };
        let mut mbox = MboxReader::new(window).map_err(|error| failed(error, self.stop))?;
        let mut header = Head::default();
        let mut deleted = 0;
        let mut ends = Ends::default();
        let mut is_broken = false;
        let mut doubts = Doubts::default();
        let mut at = start;
        let id = self.tell_folder(folder)?;
        loop {
            header.clear();
            let entry = mbox.read_message(&mut header);
            let Some(entry) = entry.map_err(|error| failed(error, self.stop))? else {
                break;
            };
            let key = Key {
                file: place.file,
                at,
            };
            at = next.load(Ordering::Relaxed);
            self.ledger.saw(1);
            ends.add(key.at, &signs, &header, entry.size);
            is_broken |= breaks_off(&header.bytes);
            if entry.is_uncertain {
                self.note(place.file, Some(key.at), Sign::UnclearEnd);
            }
            let marks = Marks::read(&header.bytes, &self.answers);
            if marks.is_deleted {
                deleted += 1;
            } else {
                let folder = self.folder_of_labels(folder, &marks);
                doubts.add(&marks.labels, &marks.sense, &self.answers);
                let line = Some((entry.sender.as_str(), entry.date));
                let date = date_of(line, || Own::read(std::mem::take(&mut header.bytes)));
                self.message(folder, key, date, entry.size)?;
            }
            self.done = place.base + mbox.position();
            self.progress()?;
        }
        if deleted > 0 {
            self.ledger
                .left_out(What::Deleted, Some(deleted), Some(id), None);
        }
        if signs.has_nearly() && !signs.has_torn() {
            self.note(place.file, None, Sign::NearlyBegins);
        }
        let cut = ends.last_cut(file, self.stop, |at, sign| self.note(place.file, at, sign))?;
        let is_broken = is_broken || ends.is_header_open;
        if is_damaged || signs.has_hole() || signs.has_torn() || is_broken {
            self.ledger.left_out(What::Damaged, None, Some(id), None);
        }
        if cut.is_some() {
            self.ledger.left_out(What::Cut, None, Some(id), None);
        }
        if let Some(question) = doubts.question() {
            self.ledger.ask(question);
        }
        Ok(cut)
    }

    fn note(&mut self, file: u32, at: Option<u64>, sign: Sign) {
        if self.notes.len() < MAX_NOTES {
            self.notes.push(Note { file, at, sign });
        }
    }

    /// The folder Gmail's labels mean, below that of the file.
    fn folder_of_labels(&mut self, file: Node, marks: &Marks) -> Node {
        let label = marks.sense.folder.and_then(|index| marks.labels.get(index));
        let Some(label) = label else {
            return file;
        };
        let mut folder = file;
        let mut end = 0;
        for piece in label.split_inclusive('/') {
            end += piece.len();
            let name = piece.trim_end_matches('/');
            if !name.trim().is_empty() {
                // `A/B` may come before `A`, which has a meaning of its own.
                let whole = label[..end].trim_end_matches('/');
                let role = marks.sense.role(whole, &self.answers);
                // The same word can be deleted mail in one message and a label of the person's own in another: those
                // are two folders.
                let exact = match role {
                    Some(role) => format!("{name}\0{role:?}"),
                    None => name.to_owned(),
                };
                folder = self.tree.node(folder, exact.as_bytes(), name, role);
            }
        }
        folder
    }
}

/// The ends of names mbox files have.
const MBOX: &[&str] = &[".mbox", ".mbx"];

/// A name without one of these ends, whatever its case; `None` when it has none of them, or is nothing else.
fn strip(name: &OsStr, ends: &[&str]) -> Option<String> {
    let bare = strip_bytes(name.as_encoded_bytes(), ends)?;
    let shown = system::name(name);
    // Of the text: the end is the same in every charset.
    let end = name.len() - bare.len();
    shown
        .get(..shown.len().checked_sub(end)?)
        .map(str::to_owned)
}

fn strip_bytes<'n>(name: &'n [u8], ends: &[&str]) -> Option<&'n [u8]> {
    ends.iter().find_map(|end| {
        let (bare, own) = name.split_at_checked(name.len().checked_sub(end.len())?)?;
        (!bare.is_empty() && own.eq_ignore_ascii_case(end.as_bytes())).then_some(bare)
    })
}

/// The copies Thunderbird makes for the search of Windows: every message once more.
fn is_copy(inside: &Path, name: &OsStr) -> bool {
    let is_among_them = inside
        .file_name()
        .is_some_and(|folder| strip(folder, &[".mozmsgs"]).is_some());
    is_among_them && strip(name, &[".wdseml"]).is_some()
}

/// What programs keep beside their mail. Only for a file in which no mail was found: a mailbox can be named
/// `example.com.html`, and `.Archive` too.
fn aside(name: &OsStr) -> Option<Aside> {
    let bytes = name.as_encoded_bytes();
    let has_end = |ends| strip_bytes(bytes, ends).is_some();
    if has_end(&[".msf"]) || name == "table_of_contents" {
        Some(Aside::Index)
    } else if has_end(&[".dat", ".html", ".plist", ".ini"]) {
        Some(Aside::Settings)
    } else {
        bytes.starts_with(b".").then_some(Aside::Hidden)
    }
}

/// What a folder is used for, by its name: the ones mail programs make, and those of a server, which Thunderbird has
/// under the server's names. A dot in front is how Maildir writes a folder. If it is only a guess that it is deleted mail
/// or junk, that has to be asked: `bin` is full of programs elsewhere.
fn role(name: &str, answers: &Labels) -> (Option<Role>, Option<Means>) {
    if let Some(means) = answers.get(name) {
        return (labels::role_of(means), None);
    }
    let name = name.trim_start_matches('.');
    let own = match name.to_lowercase().as_str() {
        "deleted messages" | "deleted items" | "deleted" => Role::Deleted,
        "junk" | "junk e-mail" | "junk email" | "bulk" | "bulk mail" => Role::Junk,
        "sent messages" | "sent items" | "sent mail" => Role::Sent,
        "unsent messages" | "outbox" => Role::Outbox,
        _ => {
            let Some((means, is_proven)) = labels::means_of_name(name) else {
                return (None, None);
            };
            let matters = matches!(means, Means::Deleted | Means::Junk);
            let guess = (!is_proven && matters).then_some(means);
            return (labels::role_of(means), guess);
        }
    };
    (Some(own), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIL: &str = "From a@example.com Mon Mar  3 10:12:00 2014\nSubject: one\n\ntext\n";

    /// Reads a message from a file that no longer gives anything back: `meanwhile` is what happens to it on the disk.
    fn read_from_bad_disk(meanwhile: impl FnOnce(&Path)) -> (ReadError, Archive) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.mbox");
        std::fs::write(&path, MAIL).unwrap();
        let mut archive = Archive::new(vec![path.clone()], Vec::new(), 1000, Labels::default());
        let stop = AtomicBool::new(false);
        let _ = archive.look(&stop, &mut |_| Ok(())).unwrap();
        // Reading is refused here, as from a disk with a bad place.
        let deaf = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        let stamp = Stamp::of(&deaf.metadata().unwrap());
        archive.open = Some((0, deaf, stamp));
        meanwhile(&path);
        let out = tempfile::tempfile().unwrap();
        let key = Key { file: 0, at: 0 };
        (archive.read(key, &out, &stop).unwrap_err(), archive)
    }

    #[test]
    fn a_header_is_kept_as_far_as_it_goes_however_it_comes() {
        for end in ["\n", "\r\n"] {
            let header = format!("A: b{end}C: d{end}{end}");
            let all = format!("{header}text{end}{end}more");
            for size in 1..all.len() {
                let mut head = Head::default();
                for piece in all.as_bytes().chunks(size) {
                    head.write_all(piece).unwrap();
                }
                assert_eq!(head.bytes, header.as_bytes(), "{size}");
                assert!(head.is_whole);
            }
        }
        // One without an end takes no more than its room.
        let mut head = Head::default();
        for _ in 0..=MAX_HEADER_BYTES / 1000 {
            head.write_all(&[b'x'; 1000]).unwrap();
        }
        assert!(head.is_whole && head.bytes.len() == MAX_HEADER_BYTES);
    }

    #[test]
    fn more_files_than_there_can_be_are_told() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["a", "b", "c", "d"] {
            std::fs::write(folder.path().join(name), MAIL).unwrap();
        }
        let roots = vec![folder.path().to_owned()];
        let mut archive = Archive::new(roots, Vec::new(), 1000, Labels::default());
        archive.most_files = 2;
        let losses = archive
            .look(&AtomicBool::new(false), &mut |_| Ok(()))
            .unwrap();
        let left_out = losses.left_out.iter().map(|own| (own.what, own.count));
        assert_eq!(
            left_out.collect::<Vec<_>>(),
            [(What::Rest, Some(1)), (What::Rest, None)]
        );
        assert_eq!((losses.account.seen, losses.account.given), (3, 2));
    }

    #[test]
    fn what_a_folder_is_for_is_in_its_name() {
        for (name, expected) in [
            ("Trash", Some(Role::Deleted)),
            ("trash", Some(Role::Deleted)),
            (".Trash", Some(Role::Deleted)),
            ("Deleted Items", Some(Role::Deleted)),
            ("Papierkorb", Some(Role::Deleted)),
            ("Çöp Kutusu", Some(Role::Deleted)),
            ("Bin", Some(Role::Deleted)),
            ("Spam", Some(Role::Junk)),
            ("Junk E-mail", Some(Role::Junk)),
            ("Bulk Mail", Some(Role::Junk)),
            ("Sent Items", Some(Role::Sent)),
            ("Unsent Messages", Some(Role::Outbox)),
            ("Entwürfe", Some(Role::Drafts)),
            ("Inbox", None),
            ("Trash (2)", None),
            ("Rome", None),
        ] {
            let (role, guess) = role(name, &Labels::default());
            assert_eq!(role, expected, "{name}");
            let is_guess = ["Çöp Kutusu", "Bin"].contains(&name);
            assert_eq!(guess, is_guess.then_some(Means::Deleted), "{name}");
        }
        let mut answers = Labels::default();
        answers.insert("bin".to_owned(), Means::Folder);
        answers.insert("Rome".to_owned(), Means::Junk);
        assert_eq!(role("bin", &answers), (None, None));
        assert_eq!(role("Rome", &answers), (Some(Role::Junk), None));
    }

    #[test]
    fn one_bad_place_is_about_the_message() {
        let (error, _) = read_from_bad_disk(|_| ());
        assert!(matches!(error, ReadError::Damaged), "{error:?}");
        assert!(error.is_about_message());
    }

    #[test]
    fn a_disk_that_is_gone_is_about_the_source() {
        let (error, archive) = read_from_bad_disk(|path| std::fs::remove_file(path).unwrap());
        assert!(
            matches!(error, ReadError::Source(OpenError::Missing)),
            "{error:?}"
        );
        assert!(!error.is_about_message() && archive.open.is_none());
    }

    #[test]
    fn another_file_in_its_place_is_seen_after_a_bad_read() {
        let (error, _) = read_from_bad_disk(|path| {
            let other = path.with_extension("new");
            std::fs::write(&other, MAIL.replace("one", "two")).unwrap();
            std::fs::rename(other, path).unwrap();
        });
        assert!(
            matches!(error, ReadError::Source(OpenError::Changed)),
            "{error:?}"
        );
    }
}
