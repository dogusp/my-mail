//! Calendars and contacts in files: `.ics` and `.vcf`, alone or in a folder such as an unpacked Google Takeout.
//!
//! 1. [`find`] goes through what a person chose and gives a [`Shelf`] for each calendar and each file of contacts. The same contact in
//!    several files (Google writes one file for each group, and one with everybody) is there once.
//! 2. [`Shelf::read`] gives one [`Item`]: an event with all its changed times, or a contact.
//!
//! The other way, [`Saving`] writes a calendar or contacts into a file.
//!
//! A file is gone through piece by piece and only the places of its items are kept, so its size does not matter; one item has the limits
//! of `crates/ical`, also while it is put together from its pieces. A folder can have more files in it than a program may have open: a
//! shelf of [`find`] opens its file when it is read, and only if nobody wrote into it since.
//!
//! **Every event goes through [`Item::event`]**, also those that `crates/pst` writes. After it
//! - it is a meeting of the user's own only when its organiser has one of the user's addresses. Whoever can't be proven to be the user is
//!   somebody else, also where nobody is named: otherwise a change of it would be sent to all of its guests;
//! - every server is told that it has nobody to tell (`SCHEDULE-AGENT`), and there is no reminder that sends mail;
//! - no reminder is left that was to come before now.
//!
//! **What is left out is named**: with the item ([`ItemLoss`]) or with the shelf ([`Shelf::left_out`]).
//!
//! Everything here blocks: it belongs off the threads of the runtime.

pub(crate) mod find;
mod gate;
mod index;
mod save;
mod spans;
mod words;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;

use my_mail_ical::{Calendar, Contact, ReadError as SyntaxError};

pub use self::find::{Finds, find};
pub use self::gate::{Now, Whose};
use self::index::{Group, Index, MOST_PIECES, Span};
pub use self::save::{SaveError, Saved, Saving};
use crate::found::What;
use crate::record::Stamp;
use crate::system;

/// What a shelf holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    /// Events.
    Calendar,
    /// Contacts, and groups of them.
    Contacts,
}

/// What one item lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ItemLossKind {
    /// Its end is missing.
    End,
    /// Lines that cannot be read; the count of them.
    Lines(usize),
    /// Who holds the meeting is not said, or not by an address.
    Organizer,
    /// A reminder that would have been a mail; how many.
    MailReminder(usize),
    /// Older copies of the same event, or of the same time of it; how many.
    OlderCopy(usize),
    /// Its time zone is described at such length that it was left out: the times may be wrong.
    Zone,
}

/// Something an item lost, with the name it is about.
#[derive(Clone, PartialEq, Eq)]
pub struct ItemLoss {
    /// What.
    pub kind: ItemLossKind,
    /// The name of whom or what it is about, if there is one.
    pub name: Option<String>,
}

impl fmt::Debug for ItemLoss {
    /// Without the name.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "ItemLoss({:?})", self.kind)
    }
}

impl ItemLoss {
    const fn new(kind: ItemLossKind) -> Self {
        Self { kind, name: None }
    }
}

/// Why an item does not come out. The others may.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ItemError {
    /// It is no event or contact that can be read.
    #[error("the item cannot be read")]
    Damaged,
    /// It is larger than anything of its kind.
    #[error("the item is too large")]
    TooLarge,
    /// The file cannot be read, or is another one than it was.
    #[error("the file could not be read")]
    Read(#[source] io::Error),
}

impl From<SyntaxError> for ItemError {
    fn from(error: SyntaxError) -> Self {
        match error {
            SyntaxError::TooLarge | SyntaxError::TooManyPieces => Self::TooLarge,
            _ => Self::Damaged,
        }
    }
}

/// An event with all that is said about single times of it, or a contact.
#[derive(Debug, Clone)]
pub enum Item {
    /// An event.
    Event {
        /// A calendar with this one series in it.
        calendar: Box<Calendar>,
        /// Whose it is.
        whose: Whose,
        /// What it lost.
        losses: Vec<ItemLoss>,
    },
    /// A contact, or a group of them.
    Contact {
        /// It.
        contact: Box<Contact>,
        /// What it lost.
        losses: Vec<ItemLoss>,
    },
}

/// Where the bytes of a shelf are.
enum Bytes {
    File(File),
    /// A text in UTF-16, which is written anew.
    Memory(io::Cursor<Vec<u8>>),
    /// Nowhere now: they are in the file at the [`Place`] of the shelf.
    Away,
}

impl Bytes {
    /// The bytes of a file, and how it is now. `None` for a text in UTF-16 that is too large to be written anew.
    fn of(mut file: File) -> io::Result<Option<(Self, Stamp)>> {
        let mut start = [0; 2];
        file.rewind()?;
        let metadata = file.metadata()?;
        let (length, stamp) = (metadata.len(), Stamp::of(&metadata));
        let is_utf16 = length >= 2 && {
            file.read_exact(&mut start)?;
            matches!(start, [0xff, 0xfe] | [0xfe, 0xff])
        };
        file.rewind()?;
        if !is_utf16 {
            return Ok(Some((Self::File(file), stamp)));
        }
        if length > my_mail_ical::MAX_BYTES as u64 {
            return Ok(None);
        }
        let mut all = Vec::new();
        file.take(length).read_to_end(&mut all)?;
        let text = io::Cursor::new(from_utf16(&all));
        Ok(Some((Self::Memory(text), stamp)))
    }
}

/// Where a file is, among what a person chose.
struct Place {
    root: PathBuf,
    /// The way to it in a folder; empty when it was chosen itself.
    inside: PathBuf,
}

impl Place {
    fn open(&self) -> io::Result<File> {
        let opened = if self.inside.as_os_str().is_empty() {
            system::open_chosen(&self.root)
        } else {
            system::open_inside(&self.root, &self.inside)
        };
        opened.map(|(file, _)| file)
    }
}

impl Read for Bytes {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::File(file) => file.read(out),
            Self::Memory(bytes) => bytes.read(out),
            Self::Away => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

impl Seek for Bytes {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            Self::File(file) => file.seek(to),
            Self::Memory(bytes) => bytes.seek(to),
            Self::Away => Err(io::ErrorKind::NotFound.into()),
        }
    }
}

/// A calendar, or a file of contacts.
pub struct Shelf {
    name: String,
    bytes: Bytes,
    /// Where its file can be opened again; `None` for one that nobody can find.
    place: Option<Place>,
    index: Index,
    /// The frame that was read last: most items of a file are in the same one.
    frame: Option<(u32, Frame)>,
    /// Contacts that are in another shelf already.
    known: u64,
    /// How its file was when it was gone through.
    stamp: Stamp,
}

impl fmt::Debug for Shelf {
    /// Without its name.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Shelf")
            .field("kind", &self.kind())
            .field("items", &self.len())
            .finish_non_exhaustive()
    }
}

/// What is around the events of a calendar.
struct Frame {
    properties: Vec<u8>,
    zones: Vec<Vec<u8>>,
    /// Which of them are called so. More than one can be.
    by_name: HashMap<Vec<u8>, Vec<usize>>,
    /// Those whose names can be written in more than one way.
    doubtful: Vec<usize>,
}

/// What stands around the events of one item as it is put together: a calendar for each that they are in.
#[derive(Default)]
struct Around {
    text: Vec<u8>,
    /// The zones that this calendar has already, and the names that were looked for.
    zones: HashSet<usize>,
    names: HashSet<Vec<u8>>,
    has_all: bool,
}

impl Around {
    /// Puts something behind the rest, as long as `crates/ical` would still read it.
    fn add(&mut self, bytes: &[u8]) -> Result<(), ItemError> {
        if self.text.len() + bytes.len() > my_mail_ical::MAX_BYTES {
            return Err(ItemError::TooLarge);
        }
        self.text.extend(bytes);
        Ok(())
    }

    fn begin(&mut self, frame: &Frame) -> Result<(), ItemError> {
        (self.zones, self.names, self.has_all) = (HashSet::new(), HashSet::new(), false);
        self.add(b"BEGIN:VCALENDAR\r\n")?;
        self.add(&frame.properties)?;
        self.add(b"\r\n")?;
        self.add_zones(frame, frame.doubtful.iter().copied())
    }

    /// Each once, however many events of the item name it.
    fn add_zones(
        &mut self,
        frame: &Frame,
        zones: impl IntoIterator<Item = usize>,
    ) -> Result<(), ItemError> {
        for zone in zones {
            if self.zones.insert(zone) {
                self.add(&frame.zones[zone])?;
            }
        }
        Ok(())
    }

    /// Adds the zones that an event names. The others are of no use to it, and there can be hundreds.
    fn add_named(&mut self, frame: &Frame, event: &[u8]) -> Result<(), ItemError> {
        let event = unfolded(event);
        let (mut is_one_named, mut is_one_there) = (false, false);
        for name in zone_names(&event) {
            is_one_named = true;
            let Some(zones) = frame.by_name.get(name) else {
                continue;
            };
            is_one_there = true;
            if !self.names.contains(name) {
                self.names.insert(name.to_vec());
                self.add_zones(frame, zones.iter().copied())?;
            }
        }
        // Where none is found though one is named, it is written in another way here than there.
        if is_one_named && !is_one_there && !self.has_all {
            self.has_all = true;
            self.add_zones(frame, 0..frame.zones.len())?;
        }
        Ok(())
    }
}

/// What all zones of a calendar may take together. All that there are take less than 1 MB.
const MOST_ZONES: u64 = 16 * 1024 * 1024;

impl Shelf {
    /// Goes through `file`. `None` when it is neither a calendar nor has it contacts in it.
    ///
    /// # Errors
    /// When the file cannot be read.
    pub fn open(name: &str, file: File) -> io::Result<Option<Self>> {
        Self::open_among(name, file, &mut { MOST_PIECES })
    }

    /// The same for one of several: `pieces` is how many events and contacts all of them together may still have, and what this one has is
    /// taken off.
    fn open_among(name: &str, file: File, pieces: &mut usize) -> io::Result<Option<Self>> {
        let Some((bytes, stamp)) = Bytes::of(file)? else {
            return Ok(None);
        };
        let mut shelf = Self {
            name: name.to_owned(),
            bytes,
            place: None,
            index: Index::default(),
            frame: None,
            known: 0,
            stamp,
        };
        let mut left = *pieces;
        shelf.index = Index::of(&mut shelf.bytes, &mut left)?;
        if shelf.index.kind.is_none() {
            return Ok(None);
        }
        if shelf.kind() == ItemKind::Calendar
            && let Some(own) = shelf.own_name()?
        {
            shelf.name = own;
        }
        *pieces = left;
        Ok(Some(shelf))
    }

    /// Closes its file, if it can be opened again.
    pub(crate) fn put_away(&mut self) {
        if self.place.is_some() {
            (self.bytes, self.frame) = (Bytes::Away, None);
        }
    }

    /// Opens its file again, if it is still the same.
    fn wake(&mut self) -> io::Result<()> {
        if !matches!(self.bytes, Bytes::Away) {
            return Ok(());
        }
        let place = self.place.as_ref().ok_or(io::ErrorKind::NotFound)?;
        match Bytes::of(place.open()?)? {
            Some((bytes, stamp)) if stamp == self.stamp => {
                self.bytes = bytes;
                Ok(())
            }
            _ => Err(io::Error::other("the file has changed")),
        }
    }

    /// The name that a calendar has in its file (`X-WR-CALNAME`).
    fn own_name(&mut self) -> io::Result<Option<String>> {
        if self.index.frames.is_empty() {
            return Ok(None);
        }
        let frame = self.frame(0)?;
        let text = [
            b"BEGIN:VCALENDAR\r\n",
            &frame.properties[..],
            b"\r\nEND:VCALENDAR\r\n",
        ];
        let calendar = Calendar::read(&text.concat()).ok();
        let name = calendar.and_then(|calendar| calendar.name());
        Ok(name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty()))
    }

    /// What it is called: a calendar by itself or by its file, contacts by their file. A stranger's words.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What it holds.
    #[must_use]
    pub fn kind(&self) -> ItemKind {
        self.index.kind.unwrap_or(ItemKind::Calendar)
    }

    /// How many items it has.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.index.groups.len()
    }

    /// Whether it has none: an empty calendar.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.index.groups.is_empty()
    }

    /// What else is in it and does not come out, by its kind; the numbers are above 0. `None` when nobody can say how many.
    #[must_use]
    pub fn left_out(&self) -> Vec<(What, Option<u64>)> {
        let index = &self.index;
        [
            (What::Tasks, index.tasks),
            (What::Journal, index.journals),
            (What::Other, index.others),
            (What::Rest, index.rest),
        ]
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .map(|(what, count)| (what, Some(count)))
        .collect()
    }

    /// How many of its contacts are in another shelf too, and are not here for that.
    #[must_use]
    pub const fn known(&self) -> u64 {
        self.known
    }

    /// Reads the item number `at`, from 0. An event is as [`Item::event`] leaves it.
    ///
    /// # Errors
    /// [`ItemError`]; after [`ItemError::Read`] the others will not come out either.
    pub fn read(&mut self, at: usize, now: &Now<'_>) -> Result<Item, ItemError> {
        let group = self.index.groups.get(at).ok_or(ItemError::Damaged)?;
        let group = Group {
            spans: group.spans.clone(),
            is_cut: group.is_cut,
        };
        let size: u64 = group.spans.iter().map(|span| span.length).sum();
        if size > my_mail_ical::MAX_BYTES as u64 {
            return Err(ItemError::TooLarge);
        }
        self.wake().map_err(ItemError::Read)?;
        match self.kind() {
            ItemKind::Contacts => self.contact(&group),
            ItemKind::Calendar => self.event(&group, now),
        }
    }

    /// Whether nobody wrote into its file since it was gone through.
    pub(crate) fn is_untouched(&self) -> io::Result<bool> {
        match &self.bytes {
            Bytes::File(file) => Ok(Stamp::of(&file.metadata()?) == self.stamp),
            // It is read out of the memory.
            Bytes::Memory(_) => Ok(true),
            Bytes::Away => {
                let place = self.place.as_ref().ok_or(io::ErrorKind::NotFound)?;
                Ok(Stamp::of(&place.open()?.metadata()?) == self.stamp)
            }
        }
    }

    fn contact(&mut self, group: &Group) -> Result<Item, ItemError> {
        let mut text = Vec::new();
        for span in &group.spans {
            self.take(*span, &mut text).map_err(ItemError::Read)?;
        }
        if group.is_cut {
            text.extend(b"\r\nEND:VCARD\r\n");
        }
        Item::contact(&text, group.is_cut)
    }

    fn event(&mut self, group: &Group, now: &Now<'_>) -> Result<Item, ItemError> {
        let mut around = Around::default();
        let mut last = None;
        let mut is_unknown_zone = false;
        for span in &group.spans {
            let mut event = Vec::new();
            self.take(*span, &mut event).map_err(ItemError::Read)?;
            let is_next = last != Some(span.frame);
            if is_next {
                if last.is_some() {
                    around.add(b"END:VCALENDAR\r\n")?;
                }
                last = Some(span.frame);
                is_unknown_zone |= self.index.frames[span.frame as usize].has_lost_zones;
            }
            let frame = self.frame(span.frame).map_err(ItemError::Read)?;
            if is_next {
                around.begin(frame)?;
            }
            around.add_named(frame, &event)?;
            around.add(&event)?;
            // One that ends in the middle.
            around.add(b"\r\n")?;
            if group.is_cut {
                around.add(b"END:VEVENT\r\n")?;
            }
        }
        around.add(b"END:VCALENDAR\r\n")?;
        let mut item = Item::event(&around.text, now)?;
        if let Item::Event { losses, .. } = &mut item {
            if group.is_cut {
                // The line that ends what does not end is one of mine.
                losses.retain(|loss| !matches!(loss.kind, ItemLossKind::Lines(_)));
                losses.push(ItemLoss::new(ItemLossKind::End));
            }
            if is_unknown_zone {
                losses.push(ItemLoss::new(ItemLossKind::Zone));
            }
        }
        Ok(item)
    }

    /// Puts a piece of the file behind `out`.
    fn take(&mut self, span: Span, out: &mut Vec<u8>) -> io::Result<()> {
        self.bytes.seek(SeekFrom::Start(span.at))?;
        let taken = (&mut self.bytes).take(span.length).read_to_end(out)?;
        if taken as u64 == span.length {
            Ok(())
        } else {
            Err(io::ErrorKind::UnexpectedEof.into())
        }
    }

    fn frame(&mut self, number: u32) -> io::Result<&Frame> {
        if self
            .frame
            .as_ref()
            .is_none_or(|(known, _)| *known != number)
        {
            let place = self.index.frames[number as usize].clone();
            let mut properties = Vec::new();
            for span in place.properties.iter() {
                self.take(*span, &mut properties)?;
                properties.extend(b"\r\n");
            }
            let mut frame = Frame {
                properties,
                zones: Vec::new(),
                by_name: HashMap::new(),
                doubtful: Vec::new(),
            };
            for span in place.zones.iter() {
                let mut zone = Vec::new();
                self.take(*span, &mut zone)?;
                zone.extend(b"\r\n");
                let document = my_mail_ical::Document::read(&zone).ok();
                let named = document.as_ref().and_then(|document| {
                    let name = document.components.first()?.property("TZID")?;
                    Some(name.as_text().trim().as_bytes().to_vec())
                });
                let at = frame.zones.len();
                frame.zones.push(zone);
                let Some(name) = named else {
                    continue;
                };
                // `Mine, here` is also `Mine\, here`, and a quote is `^'`.
                if name.iter().any(|byte| b"\\,;^\"\n".contains(byte)) {
                    frame.doubtful.push(at);
                }
                frame.by_name.entry(name).or_default().push(at);
            }
            self.frame = Some((number, frame));
        }
        self.frame
            .as_ref()
            .map(|(_, frame)| frame)
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
}

/// The time zones that an event names, as they stand there (`TZID=…`). `text` has its lines put together.
fn zone_names(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    memchr::memchr_iter(b'=', text).filter_map(move |at| {
        let before = text[..at].trim_ascii_end();
        let (before, name) = before.split_at_checked(before.len().checked_sub(4)?)?;
        // Not `X-LIC-TZID`, for example.
        let is_longer = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'-';
        if !name.eq_ignore_ascii_case(b"TZID") || before.last().is_some_and(is_longer) {
            return None;
        }
        let value = text[at + 1..].trim_ascii_start();
        let (value, ends) = match value.strip_prefix(b"\"") {
            Some(quoted) => (quoted, &b"\"\n"[..]),
            // The last one is in no name: it begins the next one.
            None => (value, &b";:,\n="[..]),
        };
        let end = value.iter().position(|byte| ends.contains(byte));
        Some(value[..end.unwrap_or(value.len())].trim_ascii())
    })
}

/// The text with its lines put together, to look for a name in it.
fn unfolded(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = memchr::memchr2(b'\r', b'\n', rest) {
        out.extend(&rest[..at]);
        let end = if rest[at..].starts_with(b"\r\n") {
            2
        } else {
            1
        };
        rest = &rest[at + end..];
        if let Some(b' ' | b'\t') = rest.first() {
            rest = &rest[1..];
        } else {
            out.push(b'\n');
        }
    }
    out.extend(rest);
    out
}

fn from_utf16(bytes: &[u8]) -> Vec<u8> {
    let read: fn([u8; 2]) -> u16 = if bytes.starts_with(&[0xff, 0xfe]) {
        u16::from_le_bytes
    } else {
        u16::from_be_bytes
    };
    let (units, _) = bytes.get(2..).unwrap_or_default().as_chunks::<2>();
    char::decode_utf16(units.iter().map(|unit| read(*unit)))
        .map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect::<String>()
        .into_bytes()
}

#[cfg(test)]
mod tests;
