//! The signs that something happened to a file of messages. None of them brings anything back.
//!
//! There are two levels. **Damage** is what no healthy mailbox can have, and the person is told: a hole of zeros
//! ([`Signs::has_hole`]), a torn line `From …` with the header of a message right after it ([`Signs::has_torn`]), a header
//! that breaks off and goes on with that of another message ([`breaks_off`]), and an end for which two signs speak
//! ([`Ending::is_cut`]). A **weak sign** alone is in many healthy mailboxes, so it is only noted in the record
//! ([`Sign`](crate::Sign)).

use std::io::{self, BufRead, Read as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// A line is looked at as far as this. The line before a message is much shorter.
const MAX_LINE: usize = 1000;
/// Lines are read in pieces of this size.
const PIECE: u64 = 8 * 1024;
/// So many bytes that are zero, one after the other, are no mail: a hole, as a bad disk leaves it. Twice as many are
/// always found.
const HOLE: usize = 32;
/// A body that is shorter than its length by more than this is far shorter.
const FAR: u64 = 64;
const FROM: &[u8] = b"From ";
const WEEKDAYS: [&[u8]; 7] = [b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat", b"Sun"];
const MONTHS: [&[u8]; 12] = [
    b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec",
];
/// Fields that nearly every message has, in lower case.
const KNOWN: [&str; 8] = [
    "from",
    "to",
    "date",
    "subject",
    "received",
    "message-id",
    "return-path",
    "mime-version",
];

/// Those of them a message has once.
const ONCE: [&str; 4] = ["from", "date", "subject", "message-id"];

/// Which of the fields of nearly every message this is.
pub(crate) fn known_field(name: &str) -> Option<usize> {
    KNOWN
        .iter()
        .position(|known| name.eq_ignore_ascii_case(known))
}

/// The name of the field a line begins, if it is one.
fn field_name(line: &[u8]) -> Option<&str> {
    let is_in_name = |byte: &u8| byte.is_ascii_graphic() && *byte != b':';
    let end = line.iter().position(|byte| !is_in_name(byte))?;
    let is_name = end > 0 && line[end] == b':';
    is_name.then(|| std::str::from_utf8(&line[..end]).ok())?
}

/// Whether a line is one of those a header begins with: also those a mail program puts on top.
fn begins_header(line: &[u8]) -> bool {
    field_name(line).is_some_and(|name| {
        let begins_with = |start: &str| {
            let own = name.get(..start.len());
            own.is_some_and(|own| own.eq_ignore_ascii_case(start))
        };
        known_field(name).is_some() || begins_with("x-") || begins_with("content-")
    })
}

fn words(line: &[u8]) -> Vec<&[u8]> {
    let words = line.split(u8::is_ascii_whitespace);
    words.filter(|word| !word.is_empty()).collect()
}

/// Whether there is a date as in the line before a message: `Mon Mar  3 10:12:00 2014`. The
/// reader of mbox files wants all five.
fn has_date(words: &[&[u8]]) -> bool {
    words
        .windows(5)
        .any(|own| WEEKDAYS.contains(&own[0]) && MONTHS.contains(&own[1]) && own[3].contains(&b':'))
}

/// Whether a line says when, as the one before a message does.
fn says_when(line: &[u8]) -> bool {
    // As the reader of mbox files sees it.
    let is_time = |word: &&[u8]| {
        let mut parts = word.split(|byte| *byte == b':');
        let is_number = |part: Option<&[u8]>| {
            part.is_some_and(|part| {
                matches!(part.len(), 1 | 2) && part.iter().all(u8::is_ascii_digit)
            })
        };
        is_number(parts.next()) && is_number(parts.next())
    };
    let is_year = |word: &&[u8]| word.len() == 4 && word.iter().all(u8::is_ascii_digit);
    let words = words(line);
    let has_both = || words.iter().any(is_time) && words.iter().any(is_year);
    has_date(&words) || has_both()
}

/// Whether a line begins a message, after an empty one.
pub(crate) fn is_separator(line: &[u8]) -> bool {
    line.starts_with(FROM) && says_when(line)
}

fn is_near_from(line: &[u8]) -> bool {
    let others = line.iter().zip(FROM).filter(|(own, from)| own != from);
    line.len() > FROM.len() && others.count() == 1
}

/// Whether a line in the first column is what is left of the one before a message: an address and the whole time up to
/// the end, and nothing else but a damaged `From`; or a whole `From`, an address and a day whose time is destroyed. With the header of a message after it there is no other way for it to
/// come about; in a text such a line is marked, or it is a whole one.
pub(crate) fn is_torn_separator(line: &[u8]) -> bool {
    if line.first().is_none_or(u8::is_ascii_whitespace) {
        return false;
    }
    let words = words(line);
    let is_address = |word: &[u8]| {
        let at = word.iter().position(|byte| *byte == b'@');
        at.is_some_and(|at| at > 0 && at + 1 < word.len())
    };
    // Thunderbird names nobody.
    let is_sender = |word: &[u8]| is_address(word) || word == b"-";
    if line.starts_with(FROM) {
        let [_, sender, weekday, month, ..] = words.as_slice() else {
            return false;
        };
        let is_day = WEEKDAYS.contains(weekday) && MONTHS.contains(month);
        return is_sender(sender) && is_day && !says_when(line);
    }
    let is_year = |word: &[u8]| word.len() == 4 && word.iter().all(u8::is_ascii_digit);
    // The zone is before the year, if there is one.
    let begin = [5, 6].into_iter().find_map(|length| {
        let begin = words.len().checked_sub(length)?;
        let date = &words[begin..];
        let is_date = WEEKDAYS.contains(&date[0])
            && MONTHS.contains(&date[1])
            && date[3].contains(&b':')
            && date.last().is_some_and(|word| is_year(word));
        is_date.then_some(begin)
    });
    match begin.map(|begin| &words[..begin]) {
        Some([address]) => is_address(address),
        Some([word, address]) => {
            // One letter is another, or the first ones are gone.
            let is_from = is_near_from(line) || [&b"rom"[..], b"om", b"m"].contains(word);
            is_from && is_sender(address)
        }
        _ => false,
    }
}

/// Whether a header breaks off in the middle of a line, and that of another message goes on behind it: two of the
/// fields a message has once are there once more.
pub(crate) fn breaks_off(header: &[u8]) -> bool {
    let once = |name: &str| known_field(name).filter(|known| ONCE.contains(&KNOWN[*known]));
    let (mut before, mut again) = (0_u32, 0_u32);
    let mut is_broken = false;
    for line in header.split(|byte| *byte == b'\n') {
        let is_folded = line.first().is_none_or(u8::is_ascii_whitespace);
        if is_folded || line.starts_with(FROM) || line.starts_with(b">From ") {
            continue;
        }
        let Some(name) = field_name(line) else {
            is_broken = true;
            continue;
        };
        if let Some(known) = once(name) {
            if is_broken && before & 1 << known != 0 {
                again |= 1 << known;
            }
            before |= 1 << known;
        }
    }
    again.count_ones() > 1
}

/// Whether a line, with a header after it, once began a message and does so no more: one letter of `From ` is another,
/// or only its end is left, with the time.
pub(crate) fn is_nearly_separator(line: &[u8]) -> bool {
    if line.first().is_none_or(u8::is_ascii_whitespace) {
        // The rest of the line before it.
        return false;
    }
    let marks = line.iter().take_while(|byte| **byte == b'>').count();
    if line[marks..].starts_with(FROM) {
        // It is one, or a text in which it was marked.
        return false;
    }
    let is_near = is_near_from(line);
    let is_field = field_name(line).is_some();
    if is_near && !is_field {
        return true;
    }
    (is_near || !is_field) && says_when(line)
}

/// Whether a line, after an empty one, began a message, and its time is gone.
fn has_lost_time(line: &[u8]) -> bool {
    let is_day = |own: &[&[u8]]| WEEKDAYS.contains(&own[0]) && MONTHS.contains(&own[1]);
    line.starts_with(FROM) && words(line).windows(2).any(is_day) && !is_separator(line)
}

/// What was seen, for whoever did not read it himself.
#[derive(Debug, Clone, Default)]
pub(crate) struct Signs(Arc<AtomicU8>);

impl Signs {
    const HOLE: u8 = 1;
    const NEARLY: u8 = 2;
    const AFTER_EMPTY: u8 = 4;
    const ZERO: u8 = 8;
    const TORN: u8 = 16;

    fn has(&self, sign: u8) -> bool {
        self.0.load(Ordering::Relaxed) & sign != 0
    }

    /// Whether there is a hole in what was read, or zeros at its end: a hole that reaches over the end of a file can be
    /// as short as one likes.
    pub(crate) fn has_hole(&self) -> bool {
        self.has(Self::HOLE | Self::ZERO)
    }

    /// Whether a torn line `From …` has the header of a message after it.
    pub(crate) fn has_torn(&self) -> bool {
        self.has(Self::TORN)
    }

    /// Whether a line nearly began a message: a weak sign.
    pub(crate) fn has_nearly(&self) -> bool {
        self.has(Self::NEARLY)
    }

    /// Whether the line before the one that was read last is empty.
    pub(crate) fn is_after_empty(&self) -> bool {
        self.has(Self::AFTER_EMPTY)
    }
}

/// Looks for them in what is read, piece by piece.
#[derive(Default)]
pub(crate) struct Watch {
    signs: Signs,
    /// The same, as nobody else writes them.
    own: u8,
    /// The line that is being read, and the one before it.
    line: Vec<u8>,
    before: Vec<u8>,
    /// The known fields after a torn line, as long as nothing else comes.
    torn: Option<u32>,
}

impl Watch {
    pub(crate) fn signs(&self) -> Signs {
        self.signs.clone()
    }

    fn set(&mut self, sign: u8, is_there: bool) {
        self.own = if is_there {
            self.own | sign
        } else {
            self.own & !sign
        };
    }

    pub(crate) fn add(&mut self, bytes: &[u8]) {
        let (pieces, _) = bytes.as_chunks::<HOLE>();
        if pieces.contains(&[0; HOLE]) {
            self.set(Signs::HOLE, true);
        }
        if let Some(last) = bytes.last() {
            self.set(Signs::ZERO, *last == 0);
        }
        let mut start = 0;
        for end in memchr::memchr_iter(b'\n', bytes) {
            self.add_to_line(&bytes[start..=end]);
            self.end_line();
            start = end + 1;
        }
        self.add_to_line(&bytes[start..]);
        self.signs.0.store(self.own, Ordering::Relaxed);
    }

    /// As much as is needed to see what it is.
    fn add_to_line(&mut self, bytes: &[u8]) {
        let room = MAX_LINE - self.line.len();
        self.line.extend_from_slice(&bytes[..bytes.len().min(room)]);
    }

    fn end_line(&mut self) {
        let line = self.line.trim_ascii_end();
        let before = self.before.trim_ascii_end();
        // At the beginning nothing is before it, not even an empty line.
        let is_after_empty = before.is_empty() && !self.before.is_empty();
        let is_lost = begins_header(line) && is_nearly_separator(before)
            || is_after_empty && has_lost_time(line);
        let mut torn = self.torn;
        if let Some(name) = field_name(line) {
            if is_torn_separator(before) {
                torn = Some(0);
            }
            let known = known_field(name).map_or(0, |known| 1 << known);
            torn = torn.map(|fields| fields | known);
        } else if !line.first().is_some_and(u8::is_ascii_whitespace) {
            torn = None;
        }
        self.torn = torn;
        if torn.is_some_and(|fields| fields.count_ones() > 1) {
            self.set(Signs::TORN, true);
        }
        self.set(Signs::AFTER_EMPTY, is_after_empty);
        if is_lost {
            self.set(Signs::NEARLY, true);
        }
        std::mem::swap(&mut self.before, &mut self.line);
        self.line.clear();
    }

    /// What is read next is somewhere else.
    pub(crate) fn forget_line(&mut self) {
        self.line.clear();
        self.before.clear();
        self.torn = None;
    }
}

/// What a file holds whose beginning is that of no mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Remains {
    /// A message begins here, after the line `From …`.
    Mbox(u64),
    /// The header of a message, but not where it begins.
    Header,
}

/// Looks through a file for what is left of mail.
pub(crate) fn search(file: &mut impl BufRead) -> io::Result<Option<Remains>> {
    let mut remains = None;
    let mut at = 0;
    let mut line = Vec::new();
    let mut is_start = true;
    // Where the line `From …` before this header is, and which fields it has.
    let mut separator = None;
    let mut fields = 0_u32;
    loop {
        line.clear();
        let count = file.by_ref().take(PIECE).read_until(b'\n', &mut line)?;
        if count == 0 {
            return Ok(remains);
        }
        let begin = at;
        at += count as u64;
        let was_start = std::mem::replace(&mut is_start, line.ends_with(b"\n"));
        if !was_start {
            continue;
        }
        if is_separator(&line) {
            (separator, fields) = (Some(begin), 0);
        } else if let Some(name) = field_name(&line) {
            if let Some(known) = known_field(name) {
                if let Some(separator) = separator {
                    return Ok(Some(Remains::Mbox(separator)));
                }
                fields |= 1 << known;
                if fields.count_ones() > 1 {
                    remains = Some(Remains::Header);
                }
            }
        } else if !line.starts_with(b" ")
            && !line.starts_with(b"\t")
            && !line.starts_with(b">From ")
        {
            (separator, fields) = (None, 0);
        }
    }
}

/// What the header of a message says about its end.
#[derive(Debug, Default, PartialEq, Eq)]
struct Promise {
    length: Option<u64>,
    /// The line with which it ends, without its end.
    last: Option<Vec<u8>>,
}

impl Promise {
    fn of(fields: impl Iterator<Item = (String, Vec<u8>)>) -> Self {
        let mut own = Self::default();
        for (name, value) in fields {
            match name.as_str() {
                "content-length" => {
                    let text = std::str::from_utf8(&value).unwrap_or_default();
                    own.length = text.trim().parse().ok();
                }
                "content-type" => {
                    own.last = boundary(&value).map(|own| [b"--", &*own, b"--"].concat());
                }
                _ => {}
            }
        }
        own
    }
}

/// The boundary of a multipart, by the value of its `Content-Type`.
fn boundary(value: &[u8]) -> Option<Vec<u8>> {
    const NAME: &str = "boundary=";
    let text = String::from_utf8_lossy(value);
    let lower = text.to_ascii_lowercase();
    if !lower.trim_start().starts_with("multipart/") {
        return None;
    }
    let value = text.get(lower.find(NAME)? + NAME.len()..)?;
    let own = if let Some(quoted) = value.strip_prefix('"') {
        let mut own = String::new();
        let mut characters = quoted.chars();
        loop {
            match characters.next()? {
                '"' => break own,
                '\\' => own.extend(characters.next()),
                other => own.push(other),
            }
        }
    } else {
        let end = value.find(|c: char| c == ';' || c.is_ascii_whitespace());
        value[..end.unwrap_or(value.len())].to_owned()
    };
    (!own.is_empty()).then(|| own.into_bytes())
}

/// How the last message of a file ends.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ending {
    /// Its header does not end.
    pub(crate) is_header_open: bool,
    /// Its last line does not.
    pub(crate) is_line_open: bool,
    /// The last of its parts does not.
    pub(crate) are_parts_open: bool,
    /// So much is missing by the length its header says, at the least.
    pub(crate) missing: u64,
}

impl Ending {
    /// `text` is what comes after the header, whose fields these are.
    pub(crate) fn of(
        fields: impl Iterator<Item = (String, Vec<u8>)>,
        text: &mut impl BufRead,
    ) -> io::Result<Self> {
        let promise = Promise::of(fields);
        let (mut size, mut lines) = (0_u64, 0_u64);
        let mut has_last = false;
        let mut is_start = true;
        let mut line = Vec::new();
        loop {
            line.clear();
            let count = text.by_ref().take(PIECE).read_until(b'\n', &mut line)?;
            if count == 0 {
                break;
            }
            if is_start && let Some(last) = &promise.last {
                has_last |= line.trim_ascii_end() == last.trim_ascii_end();
            }
            size += count as u64;
            is_start = line.ends_with(b"\n");
            lines += u64::from(is_start);
        }
        // The length can be that with CRLF.
        let most = size.saturating_add(lines);
        Ok(Self {
            is_header_open: false,
            is_line_open: !is_start,
            are_parts_open: promise.last.is_some() && !has_last,
            missing: promise.length.unwrap_or(0).saturating_sub(most),
        })
    }

    /// Whether the message is cut off. Each sign alone is in healthy mailboxes too, so two have to speak for it. The
    /// length is one only where that of all other messages of the file is right: many have an old one of the sender.
    pub(crate) fn is_cut(self, is_length_right: bool) -> bool {
        let is_short = is_length_right && self.missing > FAR;
        let signs = [
            self.is_header_open,
            self.is_line_open,
            self.are_parts_open,
            is_short,
        ];
        signs.into_iter().filter(|is_there| *is_there).count() > 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_nearly_begins_a_message() {
        let date = "mara@example.com Mon Mar  3 10:12:00 2014";
        for line in [
            format!("Frpm {date}"),
            format!("From_{date}"),
            format!("From:{date}"),
            format!("rom {date}"),
            format!(">rom {date}"),
            date.to_owned(),
            "on Mar  3 10:12:00 2014".to_owned(),
            "Frpm m".to_owned(),
        ] {
            assert!(is_nearly_separator(line.as_bytes()), "{line}");
        }
        for line in [
            format!("From {date}"),
            format!(">>From {date}"),
            format!("Date: {date}"),
            format!("\t{date}"),
            "\tMon, 3 Mar 2014 10:12:00 +0000".to_owned(),
            "From: mara@example.com".to_owned(),
            "Frpm ".to_owned(),
            "Form mara@example.com".to_owned(),
            "text".to_owned(),
            String::new(),
        ] {
            assert!(!is_nearly_separator(line.as_bytes()), "{line}");
        }
    }

    /// The signs of a text that comes in pieces of this size.
    fn signs(text: &[u8], size: usize) -> Signs {
        let mut watch = Watch::default();
        for piece in text.chunks(size) {
            watch.add(piece);
        }
        watch.signs()
    }

    #[test]
    fn lines_are_watched_however_they_come() {
        for (text, is_nearly) in [
            ("a\n\nFrpm m\nSubject: x\n", true),
            ("a\n\nFrpm m\r\nX-Mozilla-Status: 0001\r\n", true),
            ("a\n\nFrpm m\nContent-Type: text/plain\n", true),
            ("a\nmara Mon Mar 3 10:12:00 2014\nTo: x\n", true),
            ("a\n\nFrom mara Mon Mar 3 1\n:12:00 2014\n", true),
            ("a\n\nFrom mara Mon Mar 3x10:12:00 2014\n", true),
            ("a\nFrom mara Mon Mar 3 1\n", false),
            ("a\n\nFrpm m\ntext\n", false),
            ("a\n\nFrpm m\nTel: 1\n", false),
            ("a\n\nFrpm m\n: x\n", false),
            ("a\n\nFrom m Mon Mar 3 10:12:00 2014\nTo: x\n", false),
        ] {
            for size in 1..=text.len() {
                let signs = signs(text.as_bytes(), size);
                assert_eq!(signs.has_nearly(), is_nearly, "{text} {size}");
                assert!(!signs.has_hole());
            }
        }
        let mut watch = Watch::default();
        for (piece, expected) in [("a\n", false), ("\n", false), ("b\n", true), ("c\n", false)] {
            watch.add(piece.as_bytes());
            assert_eq!(watch.signs().is_after_empty(), expected);
        }
        watch.add(b"Frpm m\n");
        watch.forget_line();
        watch.add(b"To: x\n");
        assert!(!watch.signs().has_nearly());
        // A line without an end takes no more than its room.
        watch.add(&[b'x'; 5000]);
        watch.add(&[b'x'; 5000]);
        assert_eq!(watch.line.len(), MAX_LINE);
    }

    #[test]
    fn a_hole_is_a_long_row_of_nothing_or_one_at_the_end() {
        let has_hole = |bytes: &[u8]| signs(bytes, bytes.len().max(1)).has_hole();
        let text = [b'x'; 50];
        assert!(has_hole(&[&[0; 64][..], b"x"].concat()));
        assert!(has_hole(&[&text[..], &[0; 64], b"x"].concat()));
        assert!(has_hole(&[&text[..], b"\0"].concat()));
        assert!(!has_hole(b"") && !has_hole(&text));
        assert!(!has_hole(&[&[0; 31][..], b"x"].concat()));
    }

    #[test]
    fn what_is_left_of_mail_is_found() {
        let find = |text: &str| search(&mut text.as_bytes()).unwrap();
        let line = "From m Mon Mar 3 10:12:00 2014\n";
        assert_eq!(find(&format!("xx\n{line}To: x\n")), Some(Remains::Mbox(3)));
        assert_eq!(
            find(&format!("xx\n{line}>From x\nX-A: b\n\tc\nTo: x\n")),
            Some(Remains::Mbox(3))
        );
        // Without a header after it, it is a text.
        assert_eq!(find(&format!("xx\n{line}text\nTo: x\n")), None);
        assert_eq!(find(&format!("xx\n{line}\nTo: x\n")), None);
        assert_eq!(
            find("xx\nTo: x\nX-A: b\nSubject: y\n"),
            Some(Remains::Header)
        );
        for text in ["", "To: x\n", "To: x\nTo: y\n", "To: x\n\nSubject: y\n"] {
            assert_eq!(find(text), None, "{text}");
        }
        // Not in the middle of a long line.
        let long = "x".repeat(8 * 1024);
        assert_eq!(
            find(&format!("{long}{line}{long}To: x\nSubject: y\n")),
            None
        );
    }

    #[test]
    fn what_a_header_says_about_the_end() {
        for (value, expected) in [
            ("multipart/mixed; boundary=a", Some("a")),
            (
                " Multipart/Mixed; charset=x; BOUNDARY=\"a \\\" b\"; x=y",
                Some("a \" b"),
            ),
            ("multipart/mixed; boundary=a; x=y", Some("a")),
            ("multipart/mixed; boundary=\"a", None),
            ("multipart/mixed; boundary=\"\"", None),
            ("multipart/mixed", None),
            ("text/plain; boundary=a", None),
        ] {
            let own = boundary(value.as_bytes());
            assert_eq!(own.as_deref(), expected.map(str::as_bytes), "{value}");
        }
    }

    #[test]
    fn an_end_before_the_end() {
        let of = |field: Option<(&str, &str)>, mut text: &[u8]| {
            let field = field.map(|(name, value)| (name.to_owned(), value.as_bytes().to_vec()));
            Ending::of(field.into_iter(), &mut text).unwrap()
        };
        assert!(of(None, b"text").is_line_open);
        assert_eq!(of(None, b"text\n"), Ending::default());
        assert_eq!(of(None, b""), Ending::default());
        let length = |value| Some(("content-length", value));
        // Four, and two more where each line has a CR.
        for (value, missing) in [("6", 0), ("7", 1), ("4", 0), ("x", 0)] {
            assert_eq!(of(length(value), b"a\nb\n").missing, missing);
        }
        let parts = Some(("content-type", "multipart/mixed; boundary=b"));
        assert!(of(parts, b"--b\n\ntext\n").are_parts_open);
        assert!(of(parts, b"--b\n\ntext\n--b\n").are_parts_open);
        assert!(!of(parts, b"--b\n\ntext\n--b-- \r\nmore\n").are_parts_open);
        assert!(!of(parts, b"--b\n\ntext\n--b--").are_parts_open);
        // Not in the middle of a long line.
        let long = [&[b'x'; 8 * 1024][..], b"--b--\n"].concat();
        assert!(of(parts, &long).are_parts_open);
    }

    #[test]
    fn one_sign_alone_is_no_cut() {
        let of = |[is_header_open, is_line_open, are_parts_open]: [bool; 3], missing| Ending {
            is_header_open,
            is_line_open,
            are_parts_open,
            missing,
        };
        for alone in [
            [false; 3],
            [true, false, false],
            [false, true, false],
            [false, false, true],
        ] {
            assert!(!of(alone, 0).is_cut(true), "{alone:?}");
        }
        assert!(of([true, true, false], 0).is_cut(false));
        assert!(of([false, true, true], 0).is_cut(false));
        let short = [false, true, false];
        assert!(!of([false; 3], 900).is_cut(true) && !of(short, 900).is_cut(false));
        assert!(of(short, 65).is_cut(true) && !of(short, 64).is_cut(true));
    }

    #[test]
    fn a_torn_line_is_nothing_else() {
        let date = "Mon Mar  3 10:12:00 2014";
        for line in [
            format!("Frpm mara@example.com {date}"),
            format!("From:mara@example.com {date}\r"),
            format!("Frpm - {date}"),
            format!("ara@example.com {date}"),
            format!("rom - {date}"),
            "From mara@example.com Mon Mar  3x10:12:00 2014".to_owned(),
            "From - Mon Mar  3 1".to_owned(),
            "Frpm 1@xxx Mon Mar 03 10:12:00 +0000 2014".to_owned(),
        ] {
            assert!(is_torn_separator(line.as_bytes()), "{line}");
        }
        for line in [
            format!("From mara@example.com {date}"),
            format!(">From mara@example.com {date}"),
            format!("> From mara@example.com {date}"),
            format!("\tara@example.com {date}"),
            format!("- {date}"),
            "From mara@example.com on Mon Mar 3".to_owned(),
            "From Alex Mon Mar 3".to_owned(),
            "From mara@example.com Mon".to_owned(),
            format!("Note mara@example.com {date}"),
            format!("On {date} mara@example.com wrote:"),
            format!("@ {date}"),
            format!("mara@ {date}"),
            format!("mara@example.com {date} we"),
            "\tMon, 3 Mar 2014 10:12:00 +0000".to_owned(),
            "mara@example.com Mon Mar  3 10:12:00 14".to_owned(),
            "From: mara@example.com".to_owned(),
            date.to_owned(),
            String::new(),
        ] {
            assert!(!is_torn_separator(line.as_bytes()), "{line}");
        }
    }

    #[test]
    fn a_torn_line_needs_a_header_after_it() {
        let torn = "a\n\nFrpm m@x Mon Mar 3 10:12:00 2014\n";
        for (after, is_torn) in [
            ("To: x\nDate: y\n", true),
            ("X-A: b\n\tc\r\nTo: x\r\nDate: y\r\n", true),
            ("To: x\n\nDate: y\n", false),
            ("To: x\nTo: y\n", false),
            ("text\nTo: x\nDate: y\n", false),
            ("To: x\ntext\nDate: y\n", false),
        ] {
            let text = format!("{torn}{after}");
            for size in [1, 7, text.len()] {
                let signs = signs(text.as_bytes(), size);
                assert_eq!(signs.has_torn(), is_torn, "{after}");
            }
        }
    }

    #[test]
    fn a_header_that_goes_on_with_another() {
        for (header, expected) in [
            ("From: a\nSubject: b\nDate: c\n\n", false),
            ("From: a\nSubject: b\nDa\nSubject: x\nFrom: y\n\n", true),
            // Written twice, but nothing is broken.
            ("From: a\nSubject: b\nSubject: x\nFrom: y\n\n", false),
            // A line that is none, as some programs write it.
            ("From: a\nSubject: b\nno field\nDate: x\nTo: y\n\n", false),
            (
                "From: a\nno field\nFrom: y\nReceived: x\nReceived: y\n\n",
                false,
            ),
            (
                "From: a\nSubject: b\n folded\nSubject: x\nFrom: y\n\n",
                false,
            ),
            (
                ">From x\nFrom: a\nSubject: b\nSubject: x\nFrom: y\n\n",
                false,
            ),
        ] {
            assert_eq!(breaks_off(header.as_bytes()), expected, "{header}");
        }
    }
}
