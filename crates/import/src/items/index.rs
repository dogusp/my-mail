//! Where the items of a file are. The file is gone through once, line by line; only what a line begins with is looked at.
//!
//! What counts as a component is what `crates/ical` takes for one, with one difference: an event or a contact that does not end before the
//! next one begins ends there, so that the next one is not lost in it.

use std::collections::HashMap;
use std::io::{self, Read};

use sha2::{Digest as _, Sha256};

use super::spans::Spans;
use super::{ItemKind, MOST_ZONES};

/// The most items of a file, and the most calendars in one.
const MOST_ITEMS: usize = 1_000_000;
/// The most events and contacts, each changed time of an event by itself, of all files that are gone through together. A place in the memory
/// is kept for each, and one can be as short as thirty bytes in a file.
pub(super) const MOST_PIECES: usize = 4_000_000;
/// The most of the lines about a calendar itself.
const MOST_PROPERTIES: u64 = 256 * 1024;
/// How much of a line is looked at: more than any that begins or ends something has.
const HEAD: usize = 80;
/// The most components in one another that are told apart. No item with so many can be read.
const MOST_OPEN: usize = 32;
/// The longest name of an event that is looked at.
const MOST_UID: usize = 4096;

/// A piece of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) at: u64,
    pub(super) length: u64,
    /// The calendar it is in.
    pub(super) frame: u32,
}

/// One item: an event with those that change single times of it, or a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Group {
    pub(super) spans: Vec<Span>,
    /// It does not end.
    pub(super) is_cut: bool,
}

/// A calendar in a file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct FramePlace {
    pub(super) properties: Spans,
    pub(super) zones: Spans,
    pub(super) has_lost_zones: bool,
}

/// What is in a file.
#[derive(Debug, Default)]
pub(super) struct Index {
    /// What came first in it; `None` when there is neither.
    pub(super) kind: Option<ItemKind>,
    pub(super) groups: Vec<Group>,
    pub(super) frames: Vec<FramePlace>,
    pub(super) tasks: u64,
    pub(super) journals: u64,
    pub(super) others: u64,
    /// Items beyond the most there can be.
    pub(super) rest: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Calendar,
    Event,
    Zone,
    Card,
    Other([u8; 16]),
}

impl Part {
    fn of(name: &[u8]) -> Self {
        let name = name.to_ascii_uppercase();
        match &name[..] {
            b"VCALENDAR" => Self::Calendar,
            b"VEVENT" => Self::Event,
            b"VTIMEZONE" => Self::Zone,
            b"VCARD" => Self::Card,
            _ => Self::Other(checksum(&name)),
        }
    }
}

fn checksum(bytes: &[u8]) -> [u8; 16] {
    let sum: [u8; 32] = Sha256::digest(bytes).into();
    let mut half = [0; 16];
    half.copy_from_slice(&sum[..16]);
    half
}

/// What is known of the line that is being read.
#[derive(Default)]
struct Line {
    at: u64,
    head: Vec<u8>,
    /// It goes on with the one before it.
    is_more: bool,
    is_empty: bool,
}

struct Scan {
    index: Index,
    open: Vec<(Part, u64)>,
    by_uid: HashMap<[u8; 16], usize>,
    /// The name of the event that is open, as it stands in the file.
    uid: Option<Vec<u8>>,
    is_in_uid: bool,
    /// The lines of a calendar that belong to nothing in it, up to where the last one ended.
    properties: Option<Span>,
    /// How many events and contacts there may still be.
    left: usize,
}

impl Index {
    /// Goes through `file`. It has at most `left` events and contacts, of which those it has are taken off; the others are counted in
    /// [`rest`](Self::rest).
    pub(super) fn of(file: &mut impl Read, left: &mut usize) -> io::Result<Self> {
        let mut scan = Scan {
            index: Self::default(),
            open: Vec::new(),
            by_uid: HashMap::new(),
            uid: None,
            is_in_uid: false,
            properties: None,
            left: *left,
        };
        let mut buffer = vec![0; 64 * 1024];
        let mut position = 0;
        let mut line = Line::fresh(0);
        loop {
            let read = match file.read(&mut buffer) {
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if read == 0 {
                break;
            }
            let mut rest = &buffer[..read];
            while !rest.is_empty() {
                let end = memchr::memchr2(b'\r', b'\n', rest);
                let piece = &rest[..end.unwrap_or(rest.len())];
                line.take(piece, scan.uid.as_mut().filter(|_| scan.is_in_uid));
                let Some(end) = end else {
                    position += rest.len() as u64;
                    break;
                };
                position += end as u64 + 1;
                rest = &rest[end + 1..];
                scan.line(&line, position);
                line = Line::fresh(position);
            }
        }
        scan.line(&line, position);
        while !scan.open.is_empty() {
            scan.close(position, true);
        }
        *left = scan.left;
        Ok(scan.index)
    }
}

impl Line {
    fn fresh(at: u64) -> Self {
        Self {
            at,
            head: Vec::new(),
            is_more: false,
            is_empty: true,
        }
    }

    fn take(&mut self, piece: &[u8], uid: Option<&mut Vec<u8>>) {
        let Some(first) = piece.first() else {
            return;
        };
        let mut piece = piece;
        if self.is_empty && matches!(first, b' ' | b'\t') {
            self.is_more = true;
            piece = &piece[1..];
        } else if self.is_empty && self.at == 0 {
            // The mark of UTF-8. A buffer has more than these three.
            piece = piece.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(piece);
        }
        self.is_empty = false;
        let before = self.head.len();
        if self.is_more
            && let Some(uid) = uid
        {
            uid.extend(&piece[..piece.len().min(MOST_UID.saturating_sub(uid.len()))]);
        }
        for most in [HEAD, MOST_UID] {
            if most == MOST_UID && !is_uid(&self.head) {
                break;
            }
            let already = self.head.len();
            let seen = piece.iter().filter(|byte| !byte.is_ascii_control());
            let more = seen.skip(already - before);
            self.head.extend(more.take(most.saturating_sub(already)));
        }
    }

    /// The name behind `BEGIN:` or `END:`.
    fn names(&self, word: &[u8]) -> Option<&[u8]> {
        let (start, name) = self.head.split_at_checked(word.len())?;
        (!self.is_more && start.eq_ignore_ascii_case(word)).then(|| name.trim_ascii())
    }
}

impl Scan {
    /// A line that ended before `end`.
    fn line(&mut self, line: &Line, end: u64) {
        if line.is_empty {
            // The one between CR and LF, among others.
            return;
        }
        if let Some(name) = line.names(b"BEGIN:") {
            self.begin(Part::of(name), line.at);
        } else if let Some(name) = line.names(b"END:") {
            let part = Part::of(name);
            if let Some(at) = self.open.iter().rposition(|(open, _)| *open == part) {
                while self.open.len() > at + 1 {
                    self.close(line.at, true);
                }
                self.close(end, false);
            }
        } else {
            self.property(line, end);
        }
        if !line.is_more {
            self.is_in_uid = self.uid.is_some() && is_uid(&line.head) && self.is_in_event();
        }
    }

    fn is_in_event(&self) -> bool {
        matches!(self.open[..], [(Part::Calendar, _), (Part::Event, _)])
    }

    fn property(&mut self, line: &Line, end: u64) {
        match self.open[..] {
            [(Part::Calendar, _)] => {
                let length = end - line.at;
                match &mut self.properties {
                    // Between CR and LF is one more.
                    Some(span) if span.at + span.length + 1 >= line.at || line.is_more => {
                        span.length = end - span.at;
                    }
                    _ => {
                        self.keep_properties();
                        self.properties = Some(Span {
                            at: line.at,
                            length,
                            frame: 0,
                        });
                    }
                }
            }
            _ if self.is_in_event() && !line.is_more && is_uid(&line.head) => {
                // Only the first one counts.
                if self.uid.as_ref().is_none_or(Vec::is_empty) {
                    self.uid = Some(line.head.clone());
                }
            }
            _ => {}
        }
    }

    fn keep_properties(&mut self) {
        let Some(span) = self.properties.take() else {
            return;
        };
        if let Some(frame) = self.index.frames.last_mut() {
            frame.properties.push(span, MOST_PROPERTIES);
        }
    }

    fn begin(&mut self, part: Part, at: u64) {
        self.keep_properties();
        // None of these is ever in another one of its kind, so the one before does not end. A contact can have one in it.
        if matches!(part, Part::Calendar | Part::Event)
            && let Some(before) = self.open.iter().position(|(open, _)| *open == part)
        {
            while self.open.len() > before {
                self.close(at, true);
            }
        }
        if self.open.len() == MOST_OPEN {
            return;
        }
        match (&self.open[..], part) {
            ([], Part::Calendar) => {
                self.index.kind.get_or_insert(ItemKind::Calendar);
                if self.index.kind == Some(ItemKind::Calendar)
                    && self.index.frames.len() < MOST_ITEMS
                {
                    self.index.frames.push(FramePlace::default());
                }
            }
            ([], Part::Card) => {
                self.index.kind.get_or_insert(ItemKind::Contacts);
            }
            ([(Part::Calendar, _)], Part::Event) => self.uid = Some(Vec::new()),
            _ => {}
        }
        self.open.push((part, at));
    }

    /// The last one that is open ends before `end`.
    fn close(&mut self, end: u64, is_cut: bool) {
        self.keep_properties();
        let Some((part, at)) = self.open.pop() else {
            return;
        };
        let kind = self.index.kind;
        let span = Span {
            at,
            length: end - at,
            frame: u32::try_from(self.index.frames.len().saturating_sub(1)).unwrap_or(0),
        };
        match (&self.open[..], part) {
            ([], Part::Card) if kind == Some(ItemKind::Contacts) => self.add(None, span, is_cut),
            ([(Part::Calendar, _)], Part::Event) => {
                let uid = self.uid.take().unwrap_or_default();
                if kind == Some(ItemKind::Calendar) {
                    self.add(uid_of(&uid), span, is_cut);
                } else {
                    self.index.others += 1;
                }
            }
            ([(Part::Calendar, _)], Part::Zone) => {
                if let Some(frame) = self.index.frames.last_mut() {
                    let is_kept = !is_cut && frame.zones.push(span, MOST_ZONES);
                    frame.has_lost_zones |= !is_kept;
                }
            }
            ([(Part::Calendar, _)], Part::Other(name)) => {
                if name == checksum(b"VTODO") {
                    self.index.tasks += 1;
                } else if name == checksum(b"VJOURNAL") {
                    self.index.journals += 1;
                } else {
                    self.index.others += 1;
                }
            }
            ([(Part::Calendar, _)], _) | ([], Part::Event | Part::Card) => self.index.others += 1,
            _ => {}
        }
    }

    fn add(&mut self, uid: Option<[u8; 16]>, span: Span, is_cut: bool) {
        if self.left == 0 {
            self.index.rest += 1;
            return;
        }
        if let Some(at) = uid.and_then(|uid| self.by_uid.get(&uid)) {
            let group = &mut self.index.groups[*at];
            // What does not end takes nothing with it that does.
            if !is_cut && !group.is_cut {
                group.spans.push(span);
                self.left -= 1;
                return;
            }
        }
        if self.index.groups.len() == MOST_ITEMS {
            self.index.rest += 1;
            return;
        }
        if let Some(uid) = uid {
            self.by_uid.insert(uid, self.index.groups.len());
        }
        self.left -= 1;
        self.index.groups.push(Group {
            spans: vec![span],
            is_cut,
        });
    }
}

fn is_uid(head: &[u8]) -> bool {
    head.split_at_checked(3).is_some_and(|(name, rest)| {
        name.eq_ignore_ascii_case(b"UID") && matches!(rest.first(), Some(b':' | b';'))
    })
}

/// What stands behind the name and the parameters of a `UID`; `None` for nothing.
fn uid_of(line: &[u8]) -> Option<[u8; 16]> {
    let mut is_quoted = false;
    let colon = line.iter().position(|byte| {
        is_quoted ^= *byte == b'"';
        *byte == b':' && !is_quoted
    })?;
    let uid = line[colon + 1..].trim_ascii();
    // One that is longer than is looked at could be any.
    (!uid.is_empty() && line.len() < MOST_UID).then(|| checksum(uid))
}
