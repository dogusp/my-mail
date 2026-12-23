//! Mbox files: messages one after the other, each after a line that begins with `From `.
//!
//! There is no standard, only habits. Read are
//! - *mboxrd* and *mboxo*, where a line of the text that begins with `From ` (after any number of `>`)
//!   got a `>` in front;
//! - *mboxcl2*, where nothing was changed and `Content-Length` says where the message ends. It is
//!   believed only when the next message, or the end of the file, is there, and no line that begins a message
//!   comes before it.
//!
//! In a file of the second kind such a line can be text, and which it is cannot be decided: it is then read as
//! the beginning of a message. That loses nothing, while a false length that was believed would hide a message in
//! the one before it. [`MboxEntry::is_uncertain`] tells where that was so.
//!
//! Written is mboxrd, the only one that loses nothing.
//!
//! Both go through a file piece by piece: no message is in memory, however large it is.

use std::fmt;
use std::io::{self, BufRead, Read, Seek, SeekFrom, Write};

use my_mail_model::Timestamp;

use crate::header::date::{civil_from_days, parse_date};

/// How much of a line is looked at in one piece. What makes a line special is at its start.
const PIECE: usize = 8 * 1024;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

/// Why an mbox file is not read or written further.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MboxError {
    /// The file could not be read.
    #[error("the mbox file could not be read")]
    Read(#[source] io::Error),
    /// It could not be written where it goes.
    #[error("the message could not be written")]
    Write(#[source] io::Error),
    /// It does not begin with a line that begins a message.
    #[error("this is not an mbox file")]
    NotMbox,
}

/// A message that was read from an mbox file.
#[derive(Clone, PartialEq, Eq)]
pub struct MboxEntry {
    /// The address in the line before it, as it is written. It need not be the sender's.
    pub sender: String,
    /// The time in that line, usually when it arrived. Its zone is usually missing; UTC is taken.
    pub date: Option<Timestamp>,
    /// How many bytes were written.
    pub size: u64,
    /// Whether it is not certain where it ends: by the length it gives, the message after it is a part of
    /// its text, or a line in it may be the beginning of a message whose first line is broken. All of its bytes are in this message or
    /// in the ones after it.
    pub is_uncertain: bool,
}

impl fmt::Debug for MboxEntry {
    /// Without the address.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MboxEntry")
            .field("date", &self.date)
            .field("size", &self.size)
            .field("is_uncertain", &self.is_uncertain)
            .finish_non_exhaustive()
    }
}

/// Reads the messages of an mbox file, one after the other.
pub struct MboxReader<R> {
    file: R,
    /// Where in the file the next byte is.
    position: u64,
    /// The line that begins the next message, once it was read.
    next: Option<Vec<u8>>,
    is_started: bool,
}

/// What the bytes that should be one message hold.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Within {
    /// Nothing that looks like another message.
    Nothing,
    /// A line `From …` that does not say when, with a header after it.
    MaybeMessage,
    /// A line that begins a message.
    Message,
}

/// A line, or a piece of a long one.
struct Piece {
    bytes: Vec<u8>,
    is_start: bool,
}

impl<R: BufRead + Seek> MboxReader<R> {
    /// Reads from where `file` is.
    ///
    /// # Errors
    /// When that cannot be told.
    pub fn new(mut file: R) -> Result<Self, MboxError> {
        let position = file.stream_position().map_err(MboxError::Read)?;
        Ok(Self {
            file,
            position,
            next: None,
            is_started: false,
        })
    }

    /// Where the reading is in the file, for showing how far it has come.
    #[must_use]
    pub const fn position(&self) -> u64 {
        self.position
    }

    /// Writes the next message to `out`, with the line ends of the file: LF usually, which a
    /// [`CrlfWriter`](crate::CrlfWriter) makes CRLF. `None` after the last one.
    ///
    /// # Errors
    /// When reading or writing fails, or the file is no mbox file.
    pub fn read_message(&mut self, out: &mut dyn Write) -> Result<Option<MboxEntry>, MboxError> {
        if !self.is_started {
            self.start()?;
        }
        let Some(line) = self.next.take() else {
            return Ok(None);
        };
        let (sender, date) = parse_separator(&line);
        let mut size = 0;
        let mut write = |bytes: &[u8]| {
            size += bytes.len() as u64;
            out.write_all(bytes).map_err(MboxError::Write)
        };
        let mut is_header = true;
        let mut length = None;
        // An empty line, which belongs to the message only if more of it follows.
        let mut empty: Option<Vec<u8>> = None;
        let mut after_empty = false;
        let mut is_start = true;
        let mut is_uncertain = false;
        let mut after_broken = false;
        while let Some(piece) = self.piece(is_start)? {
            is_start = piece.bytes.ends_with(b"\n");
            let bytes = piece.bytes.as_slice();
            if piece.is_start && is_separator(bytes, after_empty) {
                self.next = Some(piece.bytes);
                break;
            }
            is_uncertain |= after_broken && is_field(bytes);
            after_broken = piece.is_start && after_empty && bytes.starts_with(b"From ");
            if let Some(empty) = empty.take() {
                write(&empty)?;
            }
            let is_empty = piece.is_start && matches!(bytes, b"\n" | b"\r\n");
            after_empty = is_empty;
            if is_empty && !is_header {
                empty = Some(piece.bytes);
                continue;
            }
            // `>From ` was `From `, and `>>From ` was `>From `.
            let marks = bytes.iter().take_while(|byte| **byte == b'>').count();
            let is_marked = piece.is_start && marks > 0 && bytes[marks..].starts_with(b"From ");
            write(&bytes[usize::from(is_marked)..])?;
            if !is_header {
                continue;
            }
            if piece.is_start
                && let Some(own) = content_length(bytes)
            {
                length = Some(own);
            }
            if is_empty {
                is_header = false;
                if let Some(length) = length
                    && self.ends_after(length)?
                {
                    let within = self.look_within(length)?;
                    is_uncertain = within != Within::Nothing;
                    if within != Within::Message {
                        self.copy(length, &mut write)?;
                        after_empty = true;
                    }
                }
            }
        }
        Ok(Some(MboxEntry {
            sender,
            date,
            size,
            is_uncertain,
        }))
    }

    /// Finds the first message.
    fn start(&mut self) -> Result<(), MboxError> {
        self.is_started = true;
        while let Some(piece) = self.piece(true)? {
            if piece.bytes.starts_with(b"From ") {
                self.next = Some(piece.bytes);
                return Ok(());
            }
            if !piece.bytes.trim_ascii().is_empty() {
                return Err(MboxError::NotMbox);
            }
        }
        Ok(())
    }

    /// The next line, or the next piece of a long one; `None` at the end.
    fn piece(&mut self, is_start: bool) -> Result<Option<Piece>, MboxError> {
        let mut bytes = Vec::new();
        (&mut self.file)
            .take(PIECE as u64)
            .read_until(b'\n', &mut bytes)
            .map_err(MboxError::Read)?;
        self.position += bytes.len() as u64;
        Ok((!bytes.is_empty()).then_some(Piece { bytes, is_start }))
    }

    /// Whether another message, or the end of the file, comes after `length` bytes: a line of its own,
    /// and one that begins a message.
    fn ends_after(&mut self, length: u64) -> Result<bool, MboxError> {
        let start = self.position;
        let Some(end) = start.checked_add(length) else {
            return Ok(false);
        };
        let file_end = self.file.seek(SeekFrom::End(0)).map_err(MboxError::Read)?;
        let is_end = end <= file_end && {
            // The byte before it is one of the message, or the end of its header.
            let before = end.saturating_sub(1);
            self.file
                .seek(SeekFrom::Start(before))
                .map_err(MboxError::Read)?;
            let mut after = Vec::new();
            (&mut self.file)
                .take(PIECE as u64)
                .read_to_end(&mut after)
                .map_err(MboxError::Read)?;
            let (last, after) = after.split_at_checked(1).unwrap_or_default();
            // The empty line between two messages may be missing here.
            let after = after.strip_prefix(b"\r").unwrap_or(after);
            let (is_line, after) = match after.strip_prefix(b"\n") {
                Some(after) => (true, after),
                None => (last == b"\n", after),
            };
            let line = after
                .split(|byte| *byte == b'\n')
                .next()
                .unwrap_or_default();
            after.is_empty() || is_line && is_separator(line, true)
        };
        self.file
            .seek(SeekFrom::Start(start))
            .map_err(MboxError::Read)?;
        Ok(is_end)
    }

    /// What the next `length` bytes hold. It looks no further than to the first message in them.
    fn look_within(&mut self, length: u64) -> Result<Within, MboxError> {
        let start = self.position;
        let mut left = length;
        let (mut is_start, mut after_empty, mut after_broken) = (true, true, false);
        let mut within = Within::Nothing;
        while left > 0
            && let Some(piece) = self.piece(is_start)?
        {
            let bytes = piece.bytes.as_slice();
            left = left.saturating_sub(bytes.len() as u64);
            is_start = bytes.ends_with(b"\n");
            if piece.is_start && is_separator(bytes, after_empty) {
                within = Within::Message;
                break;
            }
            if after_broken && is_field(bytes) {
                within = Within::MaybeMessage;
            }
            after_broken = piece.is_start && after_empty && bytes.starts_with(b"From ");
            after_empty = piece.is_start && matches!(bytes, b"\n" | b"\r\n");
        }
        self.position = start;
        self.file
            .seek(SeekFrom::Start(start))
            .map_err(MboxError::Read)?;
        Ok(within)
    }

    fn copy(
        &mut self,
        length: u64,
        write: &mut impl FnMut(&[u8]) -> Result<(), MboxError>,
    ) -> Result<(), MboxError> {
        let mut left = length;
        while left > 0 {
            let buffer = match self.file.fill_buf() {
                Ok(buffer) => buffer,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(MboxError::Read(error)),
            };
            if buffer.is_empty() {
                // It got shorter while it was read.
                break;
            }
            let count = buffer
                .len()
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            write(&buffer[..count])?;
            self.file.consume(count);
            left -= count as u64;
            self.position += count as u64;
        }
        Ok(())
    }
}

/// Whether a line is a header field.
fn is_field(line: &[u8]) -> bool {
    let name = line
        .iter()
        .take_while(|byte| byte.is_ascii_graphic() && **byte != b':');
    let length = name.count();
    length > 0 && line.get(length) == Some(&b':')
}

/// The value of a `Content-Length` field.
fn content_length(line: &[u8]) -> Option<u64> {
    let line = std::str::from_utf8(line).ok()?;
    let (name, value) = line.split_once(':')?;
    if !name.eq_ignore_ascii_case("content-length") {
        return None;
    }
    value.trim().parse().ok()
}

/// Whether a line begins a message. Some programs do not mark the lines of a text that begin like it,
/// so it has to have a time and a year in it, and an empty line before it or a whole date.
fn is_separator(line: &[u8], after_empty: bool) -> bool {
    if !line.starts_with(b"From ") {
        return false;
    }
    let line = String::from_utf8_lossy(line);
    let words = line.split_ascii_whitespace().skip(1).collect::<Vec<_>>();
    if date_start(&words).is_some() {
        return true;
    }
    let is_time = |word: &&str| {
        let mut parts = word.split(':');
        let is_number = |part: Option<&str>| {
            part.is_some_and(|part| part.len() <= 2 && part.parse::<u8>().is_ok())
        };
        is_number(parts.next()) && is_number(parts.next())
    };
    let is_year = |word: &&str| word.len() == 4 && word.parse().is_ok_and(|y: u16| y > 1900);
    after_empty && words.iter().any(is_time) && words.iter().any(is_year)
}

/// Where a date as `Wed Jan  3 01:05:34 1996` begins.
fn date_start(words: &[&str]) -> Option<usize> {
    words.windows(5).position(|window| {
        WEEKDAYS.contains(&window[0]) && MONTHS.contains(&window[1]) && window[3].contains(':')
    })
}

/// The address and the time in the line before a message.
fn parse_separator(line: &[u8]) -> (String, Option<Timestamp>) {
    let line = String::from_utf8_lossy(line);
    let words = line.split_ascii_whitespace().skip(1).collect::<Vec<_>>();
    // An address can have spaces in it, in quotes.
    let start = date_start(&words).unwrap_or(1).min(words.len());
    let sender = words[..start].join(" ");
    let sender = if sender == "-" { String::new() } else { sender };
    (sender, parse_date(&words[start..].join(" ")))
}

/// Writes messages into an mbox file (mboxrd).
pub struct MboxWriter<W> {
    out: W,
}

impl<W: Write> MboxWriter<W> {
    /// Writes to `out`, which is empty or an mbox file at its end.
    pub const fn new(out: W) -> Self {
        Self { out }
    }

    /// Adds a message: who it is from, for the line before it, when it arrived, and its bytes.
    ///
    /// CRLF becomes LF, as other programs expect it in these files, and a last line without its end gets
    /// one. A message whose lines all ended in CRLF comes back byte for byte through a
    /// [`CrlfWriter`](crate::CrlfWriter), except a CR before such an end, which no file with LF can
    /// tell apart. One that is a header alone gets the empty line it lacks when it is read.
    ///
    /// # Errors
    /// When reading or writing fails. The file then ends in the middle of a message.
    pub fn write_message(
        &mut self,
        sender: Option<&str>,
        date: Timestamp,
        message: &mut dyn BufRead,
    ) -> Result<(), MboxError> {
        let sender = sender
            .filter(|sender| !sender.is_empty() && sender.bytes().all(|b| b.is_ascii_graphic()))
            .unwrap_or("MAILER-DAEMON");
        let first = format!("From {sender} {}\n", asctime(date));
        self.out
            .write_all(first.as_bytes())
            .map_err(MboxError::Write)?;
        let mut line = Vec::new();
        let mut is_start = true;
        // A CR at the end of a piece, whose LF may be in the next one.
        let mut has_cr = false;
        loop {
            line.clear();
            (&mut *message)
                .take(PIECE as u64)
                .read_until(b'\n', &mut line)
                .map_err(MboxError::Read)?;
            if line.is_empty() {
                break;
            }
            if is_start {
                let marks = line.iter().take_while(|byte| **byte == b'>').count();
                if line[marks..].starts_with(b"From ") {
                    self.write(b">")?;
                }
            }
            let is_end = line.ends_with(b"\n");
            let text = line.strip_suffix(b"\n").unwrap_or(&line);
            if has_cr && !(is_end && text.is_empty()) {
                self.write(b"\r")?;
            }
            let without_cr = text.strip_suffix(b"\r");
            has_cr = !is_end && without_cr.is_some();
            self.write(without_cr.unwrap_or(text))?;
            if is_end {
                self.write(b"\n")?;
            }
            is_start = is_end;
        }
        if has_cr {
            self.write(b"\r")?;
        }
        self.write(if is_start { b"\n" } else { b"\n\n" })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), MboxError> {
        self.out.write_all(bytes).map_err(MboxError::Write)
    }

    /// Writes what is held back, and gives back what was written to.
    ///
    /// # Errors
    /// When writing fails.
    pub fn finish(mut self) -> Result<W, MboxError> {
        self.out.flush().map_err(MboxError::Write)?;
        Ok(self.out)
    }
}

/// `Wed Jan  3 01:05:34 1996`, in UTC.
fn asctime(date: Timestamp) -> String {
    // The years that have four digits.
    let seconds = date
        .unix_millis()
        .div_euclid(1000)
        .clamp(0, 253_402_300_799);
    let (days, second) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = civil_from_days(days);
    let name = |names: &[&'static str], index: i64| {
        let index = usize::try_from(index).ok();
        index
            .and_then(|index| names.get(index))
            .copied()
            .unwrap_or_default()
    };
    format!(
        "{} {} {day:2} {:02}:{:02}:{:02} {year}",
        name(&WEEKDAYS, days % 7),
        name(&MONTHS, month - 1),
        second / 3600,
        second / 60 % 60,
        second % 60,
    )
}

#[cfg(test)]
mod tests;
