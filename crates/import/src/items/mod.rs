//! Calendars and contacts in files: `.ics` and `.vcf`, alone or in a folder such as an unpacked Google Takeout.
//!
//! 1. [`find`] goes through what a person chose and gives a [`Shelf`] for each calendar and each file of contacts. The same contact in
//!    several files (Google writes one file for each group, and one with everybody) is there once.
//! 2. [`Shelf::read`] gives one [`Item`]: an event with all its changed times, or a contact.
//!
//! The other way, [`Saving`] writes a calendar or contacts into a file.
//!
//! A file is gone through piece by piece and only the places of its items are kept, so its size does not matter; one item has the limits
//! of `crates/ical`.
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

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

use my_mail_ical::{Calendar, Contact, ReadError as SyntaxError};

pub use self::find::{Finds, find};
pub use self::gate::{Now, Whose};
use self::index::{Group, Index, Span};
pub use self::save::{SaveError, Saved, Saving};
use crate::found::What;
use crate::record::Stamp;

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
}

impl Read for Bytes {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::File(file) => file.read(out),
            Self::Memory(bytes) => bytes.read(out),
        }
    }
}

impl Seek for Bytes {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        match self {
            Self::File(file) => file.seek(to),
            Self::Memory(bytes) => bytes.seek(to),
        }
    }
}

/// A calendar, or a file of contacts.
pub struct Shelf {
    name: String,
    bytes: Bytes,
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
    /// Each with the name it is called by.
    zones: Vec<(Vec<u8>, Vec<u8>)>,
}

/// What all zones of a calendar may take together. All that there are take less than 1 MB.
const MOST_ZONES: u64 = 16 * 1024 * 1024;

impl Shelf {
    /// Goes through `file`. `None` when it is neither a calendar nor has it contacts in it.
    ///
    /// # Errors
    /// When the file cannot be read.
    pub fn open(name: &str, mut file: File) -> io::Result<Option<Self>> {
        let mut start = [0; 2];
        file.rewind()?;
        let metadata = file.metadata()?;
        let (length, stamp) = (metadata.len(), Stamp::of(&metadata));
        let is_utf16 = length >= 2 && {
            file.read_exact(&mut start)?;
            matches!(start, [0xff, 0xfe] | [0xfe, 0xff])
        };
        file.rewind()?;
        let bytes = if is_utf16 {
            if length > my_mail_ical::MAX_BYTES as u64 {
                return Ok(None);
            }
            let mut all = Vec::new();
            file.read_to_end(&mut all)?;
            Bytes::Memory(io::Cursor::new(from_utf16(&all)))
        } else {
            Bytes::File(file)
        };
        let mut shelf = Self {
            name: name.to_owned(),
            bytes,
            index: Index::default(),
            frame: None,
            known: 0,
            stamp,
        };
        shelf.index = Index::of(&mut shelf.bytes)?;
        if shelf.index.kind.is_none() {
            return Ok(None);
        }
        if shelf.kind() == ItemKind::Calendar
            && let Some(own) = shelf.own_name()?
        {
            shelf.name = own;
        }
        Ok(Some(shelf))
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
        let mut text = Vec::new();
        let mut last = None;
        let mut is_unknown_zone = false;
        for span in &group.spans {
            let mut event = Vec::new();
            self.take(*span, &mut event).map_err(ItemError::Read)?;
            if last != Some(span.frame) {
                if last.is_some() {
                    text.extend(b"END:VCALENDAR\r\n");
                }
                last = Some(span.frame);
                is_unknown_zone |= self.index.frames[span.frame as usize].has_lost_zones;
                text.extend(b"BEGIN:VCALENDAR\r\n");
                let frame = self.frame(span.frame).map_err(ItemError::Read)?;
                text.extend(&frame.properties);
                text.extend(b"\r\n");
            }
            let frame = self.frame(span.frame).map_err(ItemError::Read)?;
            // One that the event does not name is of no use to it, and there can be hundreds.
            let unfolded = unfolded(&event);
            let is_named = |name: &[u8]| memchr::memmem::find(&unfolded, name).is_some();
            // Where none is found though one is named, it is written in another way here than there. A name with one of these letters
            // may always be: `Mine, here` is also `Mine\, here`, and a quote is `^'`.
            let are_all = !frame.zones.iter().any(|(name, _)| is_named(name)) && is_named(b"TZID");
            let is_doubtful = |name: &[u8]| name.iter().any(|byte| b"\\,;^\"\n".contains(byte));
            for (name, zone) in &frame.zones {
                if are_all || is_doubtful(name) || is_named(name) {
                    text.extend(zone);
                }
            }
            text.extend(event);
            // One that ends in the middle.
            text.extend(b"\r\n");
            if group.is_cut {
                text.extend(b"END:VEVENT\r\n");
            }
        }
        text.extend(b"END:VCALENDAR\r\n");
        let mut item = Item::event(&text, now)?;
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
            let mut zones = Vec::new();
            for span in place.zones.iter() {
                let mut zone = Vec::new();
                self.take(*span, &mut zone)?;
                zone.extend(b"\r\n");
                let document = my_mail_ical::Document::read(&zone).ok();
                let named = document.as_ref().and_then(|document| {
                    let name = document.components.first()?.property("TZID")?;
                    Some(name.as_text().trim().as_bytes().to_vec())
                });
                zones.push((named.unwrap_or_default(), zone));
            }
            self.frame = Some((number, Frame { properties, zones }));
        }
        self.frame
            .as_ref()
            .map(|(_, frame)| frame)
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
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
