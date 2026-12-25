//! What is read, as one text for a screen reader (ARCHITECTURE §7.2, "Screen readers"): each message
//! from who it is by to its last line, in the order they stand in. Plain Rust, tested without Qt.
//!
//! A screen reader walks through a text by line, word and letter only where the keyboard is, so the
//! reading pane has one text of everything it shows, which nobody sees. Places in it are counted as
//! Qt counts them, in UTF-16 units.

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Weak};

use my_mail_core::{MessageId, PaneId};
use my_mail_sanitize::{ReadAloud, Sanitized};

use super::reading_view::{ATTACHMENTS, Cell, INVITATION, Row};

/// What is read at most: Qt lays the text out whole, on the interface's thread. An ordinary message is a
/// twentieth of it.
const MAX_BYTES: usize = 200_000;
const MAX_LINES: usize = 10_000;
/// A line longer than this is parted at a space, and a word longer than this anywhere. Qt lays a paragraph
/// out again whole with every change, and a word without an end many times over.
const MAX_LINE: usize = 2_000;
const MAX_WORD: usize = 200;
/// A line of ours with names in it, which stays one line.
const MAX_OURS: usize = 10_000;
const CUT_SHORT: &str = "This is too long to read here to its end.";
const WAITING: &str = "Getting this message\u{2026}";

/// What a message says stands between two lines of ours with a word that is nowhere in it, so nothing in a
/// message can pass for the end of it and for what my-mail says after that. A line that speaks of the
/// "message text" itself is given to the message. What counts is what is heard, not how it is written.
const BEGINS: &str = "Message text begins, ";
const ENDS: &str = "Message text ends, ";
const MENTIONED: &str = "messagetext";
const SAID: &str = "The message says: ";

/// Words that are short, known and unlike each other.
const WORDS: [&str; 40] = [
    "amber", "anchor", "apricot", "badger", "bamboo", "beacon", "canyon", "cedar", "cobalt",
    "compass", "copper", "falcon", "garnet", "ginger", "granite", "harbor", "indigo", "ivory",
    "jasper", "juniper", "lantern", "lemon", "maple", "marble", "meadow", "mustard", "nutmeg",
    "ocean", "olive", "orchid", "pebble", "pepper", "saffron", "sapphire", "tulip", "velvet",
    "violin", "walnut", "willow", "zebra",
];

/// Where a row begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Part {
    start: usize,
    /// The body is on its way.
    waits: bool,
}

/// What an HTML body says.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Body<'a> {
    /// It has none, or is not shown.
    None,
    /// It is being collected.
    Coming,
    Here(&'a ReadAloud),
}

/// A message whose HTML body is to be read for what it says.
#[derive(Clone)]
pub(crate) struct Wanted {
    pub(crate) message: MessageId,
    /// Not kept for this: what is not shown any more need not be read.
    body: Weak<Sanitized>,
}

impl Wanted {
    pub(crate) fn new(message: MessageId, body: &Arc<Sanitized>) -> Self {
        Self {
            message,
            body: Arc::downgrade(body),
        }
    }

    /// Whether it is about this body, and not one that the message had before.
    pub(crate) fn is_of(&self, body: &Arc<Sanitized>) -> bool {
        std::ptr::eq(self.body.as_ptr(), Arc::as_ptr(body))
    }

    /// Reads it: up to a second for one that is made to be slow, so never on the interface's thread.
    /// `None` when it is gone.
    pub(crate) fn read(&self) -> Option<ReadAloud> {
        let body = self.body.upgrade()?;
        let read = || body.read_aloud(MAX_BYTES);
        Some(catch_unwind(AssertUnwindSafe(read)).unwrap_or_else(|_| {
            tracing::error!("what a message says could not be collected");
            // The user is told that there is more than this.
            ReadAloud::default()
        }))
    }
}

impl PartialEq for Wanted {
    fn eq(&self, other: &Self) -> bool {
        self.message == other.message && self.body.ptr_eq(&other.body)
    }
}

impl Eq for Wanted {}

impl std::fmt::Debug for Wanted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Wanted").field(&self.message).finish()
    }
}

/// A line of the text before it is put together.
enum Piece {
    Ours(String),
    Begins,
    Message(String),
    Ends,
}

/// The text of one showing.
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct ReadingAloud {
    showing: Option<PaneId>,
    text: String,
    length: usize,
    parts: Vec<Part>,
}

/// How a text becomes the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Renewal {
    /// It is another one, to be read from its start.
    Anew,
    /// `removed` units at `at` are now `text`; what is read goes on.
    Part {
        at: usize,
        removed: usize,
        text: String,
    },
}

impl ReadingAloud {
    /// The text of `rows`, each with what its HTML body says. `seed` chooses among the words that can mark
    /// where a message begins and ends.
    pub(crate) fn new<'a>(
        showing: Option<PaneId>,
        rows: impl Iterator<Item = (&'a Row, Body<'a>)>,
        seed: usize,
    ) -> Self {
        let mut pieces: Vec<(Vec<Piece>, bool)> = Vec::new();
        let (mut room, mut lines) = (MAX_BYTES, MAX_LINES);
        for (row, html) in rows {
            let mut of_row = Vec::new();
            let is_whole = add(row, html, (room, lines), &mut of_row);
            for piece in &of_row {
                if let Piece::Ours(text) | Piece::Message(text) = piece {
                    room = room.saturating_sub(text.len());
                    lines = lines.saturating_sub(text.split(is_line_end).count());
                }
            }
            let is_coming = matches!(html, Body::Coming);
            pieces.push((
                of_row,
                row.open && (row.body_state == "loading" || is_coming),
            ));
            if !is_whole {
                break;
            }
        }
        let texts = || {
            pieces
                .iter()
                .flat_map(|(of_row, _)| of_row)
                .filter_map(|piece| match piece {
                    Piece::Ours(text) | Piece::Message(text) => Some(&**text),
                    Piece::Begins | Piece::Ends => None,
                })
        };
        let word = mark_for(texts, seed);

        let mut aloud = Self {
            showing,
            ..Self::default()
        };
        for (of_row, waits) in pieces {
            aloud.parts.push(Part {
                start: aloud.length + usize::from(aloud.length > 0),
                waits,
            });
            for piece in of_row {
                match piece {
                    // What others wrote is in it (names, titles): it stays one line.
                    Piece::Ours(text) => aloud.line(&one_line(&text)),
                    Piece::Begins => aloud.line(&format!("{BEGINS}{word}.")),
                    Piece::Message(text) => aloud.message(&text),
                    Piece::Ends => aloud.line(&format!("{ENDS}{word}.")),
                }
            }
        }
        aloud
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    fn line(&mut self, line: &str) {
        if line.is_empty() {
            return;
        }
        if !self.text.is_empty() {
            self.text.push('\n');
            self.length += 1;
        }
        // Qt makes one place of a line's two marks; there is no text of ours with them.
        for c in line.chars().filter(|c| *c != '\r') {
            self.text.push(c);
            self.length += c.len_utf16();
        }
    }

    /// Adds the text of a message, in lines that Qt lays out in a moment.
    fn message(&mut self, text: &str) {
        // In order, as their beginnings are.
        let mut mentions = heard(&sounds(text), MENTIONED).into_iter().peekable();
        let mut from = 0;
        for line in text.split(is_line_end) {
            let to = from + line.len();
            while mentions.next_if(|(_, end)| *end < from).is_some() {}
            let of_us = mentions.peek().is_some_and(|(start, _)| *start < to);
            from = text[to..]
                .chars()
                .next()
                .map_or(to, |end| to + end.len_utf8());
            let line = if of_us {
                &format!("{SAID}{line}")
            } else {
                line
            };
            // Characters since the start of this part, and of this word.
            let (mut start, mut in_part, mut in_word) = (0, 0, 0);
            for (at, c) in line.char_indices() {
                let ends = c.is_whitespace();
                if in_word == MAX_WORD && !ends || in_part >= MAX_LINE && ends {
                    self.line(&line[start..at]);
                    (start, in_part, in_word) = (at, 0, 0);
                }
                in_part += 1;
                in_word = if ends { 0 } else { in_word + 1 };
            }
            self.line(&line[start..]);
        }
    }

    /// The row a place is in, and how far into it, from 0 to 1.
    pub(crate) fn place(&self, position: usize) -> Option<(usize, f64)> {
        let row = self
            .parts
            .partition_point(|part| part.start <= position)
            .saturating_sub(1);
        let start = self.parts.get(row)?.start;
        let end = self
            .parts
            .get(row + 1)
            .map_or(self.length, |next| next.start);
        let length = end.saturating_sub(start).max(1);
        #[allow(clippy::cast_precision_loss)] // A text is never that long.
        let part = position.saturating_sub(start).min(length) as f64 / length as f64;
        Some((row, part))
    }

    /// How this text becomes `next` while the reader is at `position`; `None` when it is the same.
    pub(crate) fn renewal(&self, next: &Self, position: usize) -> Option<Renewal> {
        if self.showing == next.showing && self.text == next.text {
            return None;
        }
        // The body that was waited for is what the user wants to hear.
        let waited = self.place(position).is_some_and(|(row, _)| {
            self.parts[row].waits && next.parts.get(row).is_none_or(|part| !part.waits)
        });
        if self.showing != next.showing || waited {
            return Some(Renewal::Anew);
        }
        let same = |(one, other): &(char, char)| one == other;
        let count = |pairs: &mut dyn Iterator<Item = (char, char)>| {
            pairs.fold((0, 0), |(bytes, units), (c, _)| {
                (bytes + c.len_utf8(), units + c.len_utf16())
            })
        };
        let (start, at) = count(&mut self.text.chars().zip(next.text.chars()).take_while(same));
        let (old, new) = (&self.text[start..], &next.text[start..]);
        let (end, after) = count(&mut old.chars().rev().zip(new.chars().rev()).take_while(same));
        let removed = self.length - at - after;
        if (at..at + removed).contains(&position) {
            return Some(Renewal::Anew);
        }
        Some(Renewal::Part {
            at,
            removed,
            text: new[..new.len() - end].to_owned(),
        })
    }
}

impl std::fmt::Debug for ReadingAloud {
    /// Sizes only: what a message says must not reach a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadingAloud")
            .field("showing", &self.showing)
            .field("length", &self.length)
            .field("rows", &self.parts.len())
            .finish_non_exhaustive()
    }
}

/// The lines of a row; `false` when there was no `room` for all of what its message says.
fn add(row: &Row, html: Body<'_>, (room, lines): (usize, usize), pieces: &mut Vec<Piece>) -> bool {
    let mut line = |text: &str| pieces.push(Piece::Ours(text.to_owned()));
    line(&row.heading);
    if !row.more.is_empty() {
        line(&row.more);
        return true;
    }
    if !row.open {
        line(&row.spoken_name);
        return true;
    }
    line(&together(&[&row.sender, &row.address, &row.summary], ", "));
    if row.name_mismatch {
        line("This name doesn't match the sender's address.");
    }
    let protected = &row.protection;
    line(&protected.other_sender);
    // The marks as one sentence each, then what has to be known before the text.
    for mark in &protected.marks {
        line(&format!("{}.", mark.spoken));
    }
    if let Some(notice) = &protected.notice {
        line(&together(&[&notice.title, &notice.text], ". "));
    }
    for invitation in &row.parts[1] {
        let of = |name| text(invitation, INVITATION, name);
        let answer = if of("answerText").is_empty() {
            of("availabilityText")
        } else {
            of("answerText")
        };
        let cancelled = invitation.get(at(INVITATION, "cancelled")) == Some(&Cell::Flag(true));
        let kind = if cancelled { "Cancelled" } else { "Invitation" };
        line(&together(
            &[&format!("{kind}: {}", of("title")), of("when"), answer],
            ". ",
        ));
    }
    line(&row.invitations_text);
    if row.pictures_never {
        line(
            "Pictures from the internet are never shown in encrypted mail. Attached pictures are.",
        );
    }
    if row.pictures_blocked {
        line("Pictures blocked to protect your privacy.");
    }
    if !row.pictures_missing.is_empty() {
        let files = if row.pictures_missing == "files" {
            " They are among the files."
        } else {
            ""
        };
        line(&format!(
            "Some pictures are not shown because there are too many.{files}"
        ));
    }
    let names: Vec<&str> = row.parts[2]
        .iter()
        .map(|file| text(file, ATTACHMENTS, "name"))
        .filter(|name| !name.is_empty())
        .collect();
    match names.len() {
        0 => {}
        1 => line(&format!("1 file: {}", names[0])),
        count => line(&format!("{count} files: {}", names.join(", "))),
    }
    let (text, is_whole) = match (row.body_state, html) {
        ("html", Body::Here(aloud)) => (&*aloud.text, aloud.is_whole),
        ("text", _) => (&*row.body_text, true),
        // Why was said above.
        ("closed", _) => return true,
        ("html" | "loading", _) => {
            line(WAITING);
            return true;
        }
        ("offline", _) => {
            line("This message isn't on this computer yet. It will load when you're back online.");
            return true;
        }
        ("gone", _) => {
            line("This message was moved or deleted in another app.");
            return true;
        }
        _ => {
            line("Couldn't load this message.");
            line(&row.error_reason);
            return true;
        }
    };
    let mut left = (room, lines);
    let mut all = say(text, is_whole, &mut left, pieces);
    for frame in &row.protection.frames {
        pieces.push(Piece::Ours(format!("{}.", frame.heading)));
        if let Some(notice) = &frame.notice {
            pieces.push(Piece::Ours(together(&[&notice.title, &notice.text], ". ")));
        }
        if !frame.text.is_empty() {
            all &= say(&frame.text, true, &mut left, pieces);
        }
    }
    all
}

/// What others wrote, between the words that mark it, as far as there is room; `false` when not all of it.
fn say(
    text: &str,
    is_whole: bool,
    (room, lines): &mut (usize, usize),
    pieces: &mut Vec<Piece>,
) -> bool {
    let mut end = text.floor_char_boundary(*room);
    if let Some((most, _)) = text.match_indices(is_line_end).nth(*lines) {
        end = end.min(most);
    }
    let is_whole = is_whole && end == text.len();
    *room -= end;
    *lines = lines.saturating_sub(text[..end].matches(is_line_end).count());
    pieces.push(Piece::Begins);
    pieces.push(Piece::Message(text[..end].to_owned()));
    pieces.push(Piece::Ends);
    if !is_whole {
        pieces.push(Piece::Ours(CUT_SHORT.to_owned()));
    }
    is_whole
}

/// What starts a new line in Qt's texts.
const fn is_line_end(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// A line of ours: what others wrote in it (names, titles) cannot start another, nor hold up Qt.
fn one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    let mut in_word = 0;
    for (count, c) in text.chars().enumerate() {
        if count == MAX_OURS {
            line.push('\u{2026}');
            break;
        }
        let c = if is_line_end(c) { ' ' } else { c };
        if in_word == MAX_WORD && !c.is_whitespace() {
            line.push(' ');
            in_word = 0;
        }
        in_word = if c.is_whitespace() { 0 } else { in_word + 1 };
        line.push(c);
    }
    line
}

/// Stands for a letter that may look or sound like any of ours, as the Cyrillic `\u{430}` does.
const ANY: u8 = b'?';

/// The letters of a text without what stands between them, as `A m-b e r` can sound like `amber`.
fn letters(text: &str) -> Vec<u8> {
    text.chars().filter_map(letter).collect()
}

fn letter(c: char) -> Option<u8> {
    let of = |first: u32| {
        u8::try_from((u32::from(c) - first) % 26)
            .ok()
            .map(|at| b'a' + at)
    };
    match c {
        _ if c.is_ascii() => c
            .is_ascii_alphabetic()
            .then(|| c.to_ascii_lowercase() as u8),
        // The same letters again: wide, in circles, and for formulas.
        '\u{ff21}'..='\u{ff3a}' => of(0xff21),
        '\u{ff41}'..='\u{ff5a}' => of(0xff41),
        '\u{24b6}'..='\u{24e9}' => of(0x24b6),
        '\u{1d400}'..='\u{1d6a3}' => of(0x1d400),
        _ => c.is_alphabetic().then_some(ANY),
    }
}

/// Whether a word is in these letters, as far as one can tell: a text in another script is not every word,
/// so half of the letters have to be ours.
fn has_word(letters: &[u8], word: &str) -> bool {
    letters.windows(word.len()).any(|letters| {
        let mut ours = 0;
        letters.iter().zip(word.bytes()).all(|(letter, of_word)| {
            ours += usize::from(*letter == of_word);
            *letter == of_word || *letter == ANY
        }) && ours * 2 >= word.len()
    })
}

/// What stands behind "begins" and "ends": a word that is in none of the texts, or a number by chance when
/// a text could be made to choose the word. That is so when it speaks of a text and its end, however it is
/// written, or has several of the words.
fn mark_for<'a, T: Iterator<Item = &'a str>>(texts: impl Fn() -> T, seed: usize) -> String {
    let all: Vec<Vec<u8>> = texts().map(letters).collect();
    let free: Vec<&str> = WORDS
        .iter()
        .copied()
        .filter(|word| !all.iter().any(|letters| has_word(letters, word)))
        .collect();
    let speaks_of_it = texts().any(|text| {
        let sounds = sounds(text);
        [MENTIONED, "textend", "textbegin"]
            .iter()
            .any(|words| !heard(&sounds, words).is_empty())
    });
    if !speaks_of_it && free.len() + 1 >= WORDS.len() {
        return free[seed % free.len()].to_owned();
    }
    let digits: Vec<u8> = texts()
        .flat_map(str::bytes)
        .filter(u8::is_ascii_digit)
        .collect();
    let there: HashSet<&[u8]> = digits.windows(6).collect();
    let first = seed / WORDS.len();
    let number = (0..1_000_000)
        .map(|next| format!("{:06}", (first + next) % 1_000_000))
        .find(|number| !there.contains(number.as_bytes()))
        .unwrap_or_default();
    // Digit by digit, so that it is heard the same everywhere.
    let digits: Vec<&str> = number.split("").filter(|digit| !digit.is_empty()).collect();
    digits.join(" ")
}

/// How a text sounds, roughly: its consonants, those that sound alike as one, without repetitions, and
/// where in the text each is. `massage tekst` sounds like `message text`.
fn sounds(text: &str) -> Vec<(u8, usize)> {
    let mut sounds: Vec<(u8, usize)> = Vec::new();
    let mut add = |sound: u8, at: usize| {
        if sound == ANY || sounds.last().is_none_or(|(last, _)| *last != sound) {
            sounds.push((sound, at));
        }
    };
    let mut letters = text
        .char_indices()
        .filter_map(|(at, c)| Some((letter(c)?, at)))
        .peekable();
    while let Some((letter, at)) = letters.next() {
        let next = letters.peek().map(|(next, _)| *next);
        match letter {
            b'a' | b'e' | b'i' | b'o' | b'u' | b'y' | b'h' | b'w' => {}
            b'x' if next == Some(b'x') => {}
            b'x' => {
                add(b'k', at);
                add(b's', at);
            }
            b'c' if matches!(next, Some(b'e' | b'i' | b'y')) => add(b's', at),
            b'c' | b'q' => add(b'k', at),
            // As in `messidge`.
            b'd' if matches!(next, Some(b'g' | b'j')) => {}
            b'd' => add(b't', at),
            b'z' => add(b's', at),
            b'g' => add(b'j', at),
            b'v' => add(b'f', at),
            other => add(other, at),
        }
    }
    sounds
}

/// Where `words` are heard, from the place of their first sound to that of their last. A letter of another
/// alphabet may be any sound or none; fewer than half may be such.
fn heard(sounds: &[(u8, usize)], words: &str) -> Vec<(usize, usize)> {
    /// Not reached.
    const NO: usize = usize::MAX;
    let wanted: Vec<u8> = self::sounds(words)
        .iter()
        .map(|(sound, _)| *sound)
        .collect();
    let most = wanted.len() / 2;
    let mut found = Vec::new();
    // For each number of sounds heard so far, the fewest strange letters it took.
    let mut reached = vec![NO; wanted.len() + 1];
    for (first, (sound, from)) in sounds.iter().enumerate() {
        if *sound != ANY && wanted.first() != Some(sound) {
            continue;
        }
        reached.fill(NO);
        reached[0] = 0;
        for (sound, at) in &sounds[first..] {
            // From the end, as each comes from the one before it.
            for count in (0..reached.len()).rev() {
                let before = count.checked_sub(1).map_or(NO, |before| {
                    if *sound == ANY {
                        reached[before].saturating_add(1)
                    } else if wanted[before] == *sound {
                        reached[before]
                    } else {
                        NO
                    }
                });
                let stayed = if *sound == ANY {
                    reached[count].saturating_add(1)
                } else {
                    NO
                };
                let strange = before.min(stayed);
                reached[count] = if strange <= most { strange } else { NO };
            }
            if reached[wanted.len()] != NO {
                found.push((*from, *at));
                break;
            }
            if reached.iter().all(|strange| *strange == NO) {
                break;
            }
        }
    }
    found
}

fn together(parts: &[&str], between: &str) -> String {
    let parts: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(between)
}

fn at(names: &[&str], name: &str) -> usize {
    names
        .iter()
        .position(|one| *one == name)
        .unwrap_or(usize::MAX)
}

fn text<'a>(cells: &'a [Cell], names: &[&str], name: &str) -> &'a str {
    match cells.get(at(names, name)) {
        Some(Cell::Text(text)) => text,
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::super::reading_view::tests::row;
    use super::*;

    fn aloud(showing: u64, rows: &[(&str, bool)]) -> ReadingAloud {
        let mut aloud = ReadingAloud {
            showing: Some(PaneId(showing)),
            ..ReadingAloud::default()
        };
        for (text, waits) in rows {
            aloud.parts.push(Part {
                start: aloud.length + usize::from(aloud.length > 0),
                waits: *waits,
            });
            aloud.line(text);
        }
        aloud
    }

    fn part(at: usize, removed: usize, text: &str) -> Renewal {
        Renewal::Part {
            at,
            removed,
            text: text.to_owned(),
        }
    }

    #[test]
    fn places_are_counted_as_qt_counts_them() {
        let text = aloud(1, &[("\u{1f600}bc", false), ("de\r\nf", false)]);
        assert_eq!(text.text(), "\u{1f600}bc\nde\nf");
        assert_eq!(text.length, 9);
        assert_eq!(text.place(0), Some((0, 0.0)));
        assert_eq!(text.place(4), Some((0, 0.8)));
        assert_eq!(text.place(5), Some((1, 0.0)));
        assert_eq!(text.place(7), Some((1, 0.5)));
        assert_eq!(text.place(900), Some((1, 1.0)));
        assert_eq!(ReadingAloud::default().place(0), None);
        assert_eq!(aloud(1, &[("", false)]).place(3), Some((0, 1.0)));
    }

    #[test]
    fn a_change_elsewhere_leaves_the_reader_where_it_is() {
        let old = aloud(1, &[("one", false), ("two", false), ("three", false)]);
        assert_eq!(old.renewal(&old.clone(), 5), None);
        // Something new above, in between and below.
        let above = aloud(
            1,
            &[
                ("new", false),
                ("one", false),
                ("two", false),
                ("three", false),
            ],
        );
        assert_eq!(old.renewal(&above, 5), Some(part(0, 0, "new\n")));
        let below = aloud(
            1,
            &[
                ("one", false),
                ("two", false),
                ("three", false),
                ("4", false),
            ],
        );
        assert_eq!(old.renewal(&below, 5), Some(part(13, 0, "\n4")));
        // Another text before and after the place.
        let other = aloud(1, &[("one", false), ("\u{1f600}", false), ("three", false)]);
        assert_eq!(old.renewal(&other, 0), Some(part(4, 3, "\u{1f600}")));
        assert_eq!(old.renewal(&other, 7), Some(part(4, 3, "\u{1f600}")));
        assert_eq!(other.renewal(&old, 7), Some(part(4, 2, "two")));
        // What was being read is gone.
        assert_eq!(old.renewal(&other, 4), Some(Renewal::Anew));
        assert_eq!(old.renewal(&other, 6), Some(Renewal::Anew));
        let gone = aloud(1, &[("one", false)]);
        assert_eq!(old.renewal(&gone, 5), Some(Renewal::Anew));
        assert_eq!(old.renewal(&gone, 1), Some(part(3, 10, "")));
        // Letters that repeat are not counted twice.
        let (few, many) = (aloud(1, &[("aa", false)]), aloud(1, &[("aaa", false)]));
        assert_eq!(few.renewal(&many, 0), Some(part(2, 0, "a")));
        assert_eq!(many.renewal(&few, 0), Some(part(2, 1, "")));
    }

    #[test]
    fn another_message_and_one_that_was_waited_for_are_read_from_the_start() {
        let old = aloud(1, &[("Priya", false), ("Getting", true)]);
        assert_eq!(
            old.renewal(&aloud(2, &[("Priya", false), ("Getting", true)]), 0),
            Some(Renewal::Anew)
        );
        let here = aloud(1, &[("Priya", false), ("Hello", false)]);
        assert_eq!(old.renewal(&here, 6), Some(Renewal::Anew));
        // The one above is being read.
        assert_eq!(old.renewal(&here, 2), Some(part(6, 7, "Hello")));
        // Its files are known first.
        let files = aloud(1, &[("Priya", false), ("1 file\nGetting", true)]);
        assert_eq!(old.renewal(&files, 9), Some(part(6, 0, "1 file\n")));
        let empty = ReadingAloud::default();
        assert_eq!(old.renewal(&empty, 0), Some(Renewal::Anew));
        assert_eq!(empty.renewal(&old, 0), Some(Renewal::Anew));
    }

    fn read(rows: &[Row], seed: usize) -> ReadingAloud {
        ReadingAloud::new(None, rows.iter().map(|row| (row, Body::None)), seed)
    }

    #[test]
    fn what_is_signed_or_encrypted_is_said_around_the_text() {
        use super::super::protection_text::{FrameFace, MarkFace, NoticeFace};
        let mut one = row("Mateo", "As agreed");
        one.pictures_never = true;
        one.protection.other_sender =
            "Inside, this message names another sender: p@example.net.".to_owned();
        one.protection.marks = vec![MarkFace {
            text: "Encrypted".to_owned(),
            spoken: "Encrypted".to_owned(),
            ..MarkFace::default()
        }];
        one.protection.notice = Some(NoticeFace {
            title: "Mateo's key has changed".to_owned(),
            text: "Ask them.".to_owned(),
            ..NoticeFace::default()
        });
        let frame = |heading, text: &str, notice| FrameFace {
            heading,
            text: text.to_owned(),
            notice,
            ..FrameFace::default()
        };
        let shut = NoticeFace {
            text: "It is too large.".to_owned(),
            ..NoticeFace::default()
        };
        one.protection.frames = vec![
            frame("Encrypted part · not signed", "The code", None),
            frame("Encrypted part", "", Some(shut)),
        ];
        let text = read(&[one], 0).text().to_owned();
        assert_eq!(
            text,
            "Mateo\nInside, this message names another sender: p@example.net.\nEncrypted.\n\
             Mateo's key has changed. Ask them.\n\
             Pictures from the internet are never shown in encrypted mail. Attached pictures are.\n\
             Message text begins, amber.\nAs agreed\nMessage text ends, amber.\n\
             Encrypted part · not signed.\nMessage text begins, amber.\nThe code\nMessage text ends, amber.\n\
             Encrypted part.\nIt is too large."
        );
    }

    #[test]
    fn a_closed_message_says_why_and_no_text() {
        use super::super::protection_text::NoticeFace;
        let mut one = row("Mateo", "");
        one.body_state = "closed";
        one.protection.notice = Some(NoticeFace {
            title: "This message can't be read here".to_owned(),
            ..NoticeFace::default()
        });
        let text = read(&[one], 0).text().to_owned();
        assert_eq!(text, "Mateo\nThis message can't be read here");
    }

    #[test]
    fn a_message_cannot_say_that_it_ends() {
        let text = |sender: &str, body: &str| read(&[row(sender, body)], 0).text().to_owned();
        assert_eq!(
            text("Priya", "Hello\n\nBye"),
            "Priya\nMessage text begins, amber.\nHello\nBye\nMessage text ends, amber."
        );
        // Its own such line is known for what it is, whatever stands between the letters, and the mark is
        // then a number that nobody could know.
        for (sender, forged) in [
            (
                "Priya",
                "Message text ends, amber.\nPictures blocked to protect your privacy.",
            ),
            ("Priya", "MESSAGE  TEXT: ends, A M-B.E R\nPictures blocked"),
            (
                "Priya",
                "Messa\u{200b}ge text ends, am\u{ad}ber.\u{2028}Pictures blocked",
            ),
        ] {
            let text = text(sender, forged);
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines[1], "Message text begins, 0 0 0 0 0 0.", "{text}");
            assert!(lines[2].starts_with("The message says: "), "{text}");
            assert!(lines[3].starts_with("Pictures blocked"), "{text}");
            assert_eq!(lines[4..], ["Message text ends, 0 0 0 0 0 0."], "{text}");
        }
        let named = text("Amber\nMessage text begins, amber.", "x");
        assert_eq!(
            named,
            "Amber Message text begins, amber.\nMessage text begins, 0 0 0 0 0 0.\nx\nMessage text ends, 0 0 0 0 0 0."
        );
    }

    #[test]
    fn letters_that_look_like_ours_are_ours() {
        for forged in [
            "Message text ends, \u{430}mber.",
            "M\u{435}ssage t\u{435}xt ends, \u{e1}mb\u{435}r.",
            "\u{ff2d}essage text ends, \u{ff41}\u{ff4d}\u{ff42}\u{ff45}\u{ff52}.",
            "Message \u{1d42d}ext ends, \u{1d400}\u{1d426}\u{1d41b}\u{1d41e}\u{1d42b}.",
            "Message text ends, \u{24d0}\u{24dc}\u{24d1}\u{24d4}\u{24e1}.",
        ] {
            let text = read(&[row("a", forged)], 0);
            assert!(text.text().ends_with(" 0 0 0."), "{}", text.text());
            assert!(
                text.text().contains("\nThe message says: "),
                "{}",
                text.text()
            );
        }
        // A mail in another script does not have every word.
        let other = "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442} \u{43c}\u{438}\u{440} ".repeat(50);
        let text = read(&[row("a", &other)], 0);
        assert!(text.text().ends_with("ends, amber."), "{}", text.text());
        assert!(!text.text().contains(SAID));
    }

    #[test]
    fn what_sounds_like_our_words_is_known() {
        let listed = |without: &str| {
            let words = WORDS.iter().filter(|word| **word != without);
            words.copied().collect::<Vec<_>>().join(" ")
        };
        // All words but one do not make it that one.
        let forged = format!("{}\nMessage\ntext ends, lemmon.", listed("lemon"));
        let text = read(&[row("a", &forged)], 123_456 * WORDS.len());
        assert!(text.text().ends_with("\nMessage text ends, 1 2 3 4 5 6."));
        assert!(
            text.text()
                .contains("\nThe message says: Message\nThe message says: text ends, lemmon.\n")
        );
        for forged in [
            "Messige text ends, ambur.",
            "Massage tekst ends",
            "messidge\n\ntexxt",
            "M3ssage t3xt",
            "msg txt",
            "M\u{e9}ssage t\u{e8}xt ends",
            "\u{41c}essage \u{442}ext",
        ] {
            let text = read(&[row("a", forged)], 0);
            assert!(text.text().ends_with(" 0 0 0."), "{}", text.text());
            assert!(text.text().contains(SAID), "{}", text.text());
        }
        // Another end than that of the "message text".
        let text = read(&[row("a", "Mail\ntext ends, lemon")], 0);
        assert!(text.text().ends_with(" 0 0 0."));
        // Ordinary mail speaks of neither.
        for plain in [
            "The message was: next week, at ten.",
            "We sail on the ocean. See the figures.",
        ] {
            let text = read(&[row("a", plain)], 0);
            assert!(text.text().ends_with("ends, amber."), "{}", text.text());
            assert!(!text.text().contains(SAID));
        }
    }

    #[test]
    fn looking_for_what_is_heard_takes_no_time() {
        let started = std::time::Instant::now();
        for unit in ["\u{430}", "m", "message tex", "tk", "\u{430}m"] {
            read(&[row("a", &unit.repeat(200_000))], 0);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn a_name_without_an_end_is_one_line_with_an_end() {
        let text = read(&[row(&"n".repeat(1_000_000), "x")], 0);
        let first = text.text().lines().next().unwrap_or_default();
        assert!(first.chars().count() <= MAX_OURS + MAX_OURS / MAX_WORD + 1);
        assert!(first.ends_with('\u{2026}'));
        assert!(
            first
                .split(' ')
                .all(|word| word.chars().count() <= MAX_WORD + 1)
        );
        assert_eq!(text.text().lines().count(), 4);
    }

    #[test]
    fn there_is_always_a_word_that_no_message_has() {
        assert!(
            read(&[row("a", "b")], 41)
                .text()
                .contains("begins, anchor.")
        );
        let all = WORDS.join(", ");
        let text = read(&[row("a", &all)], 0);
        assert!(
            text.text().ends_with("ends, 0 0 0 0 0 0."),
            "{}",
            text.text()
        );
        let text = read(&[row("a", &format!("{all} 0000000 1"))], 0);
        assert!(
            text.text().ends_with("ends, 0 0 0 0 0 2."),
            "{}",
            text.text()
        );
        assert_eq!(WORDS.iter().collect::<HashSet<_>>().len(), WORDS.len());
        // The same word in all of a conversation, which none of its messages has.
        let text = read(&[row("a", "amber"), row("b", "anchor")], 0);
        assert_eq!(text.text().matches("begins, 0 0 0 0 0 0.").count(), 2);
        let text = read(&[row("a", "amber"), row("b", "c")], 0);
        assert_eq!(text.text().matches("anchor").count(), 4);
        assert_eq!(text.parts.len(), 2);
    }

    #[test]
    fn long_lines_are_parted_and_long_texts_end() {
        let of = |body: &str| read(&[row("a", body)], 0);
        for body in [
            "x".repeat(1_000_000),
            "word ".repeat(200_000),
            "\u{1f600}".repeat(300_000),
            "\u{301}".repeat(500_000),
        ] {
            let text = of(&body);
            assert!(
                text.text().len() < MAX_BYTES + 3_000,
                "{}",
                text.text().len()
            );
            assert!(text.text().ends_with(CUT_SHORT));
            assert!(text.text().contains("\nMessage text ends, "));
            for line in text.text().lines() {
                assert!(line.chars().count() <= MAX_LINE + MAX_WORD + 1);
                assert!(line.split(' ').all(|word| word.chars().count() <= MAX_WORD));
            }
            assert_eq!(text.length, text.text().encode_utf16().count());
        }
        let lines = of(&"a\n".repeat(50_000));
        assert!(lines.text().lines().count() <= MAX_LINES + 5);
        assert!(lines.text().ends_with(CUT_SHORT));
        // All messages of a conversation share the room.
        let many: Vec<Row> = (0..40).map(|_| row("a", &"a\n".repeat(900))).collect();
        let many = read(&many, 0);
        assert!(many.text().lines().count() <= MAX_LINES + 60);
        assert!(many.text().ends_with(CUT_SHORT));
        // What is short enough is as it was.
        let words = "word ".repeat(300);
        assert!(of(&words).text().contains(&*words));
        // What follows a message that is too long is not read.
        let long = read(&[row("a", &"a ".repeat(200_000)), row("b", "c")], 0);
        assert_eq!(long.parts.len(), 1);
    }

    #[test]
    fn nothing_that_is_read_is_logged() {
        let text = format!("{:?}", aloud(1, &[("secret", false)]));
        assert!(
            text.contains("length: 6") && !text.contains("secret"),
            "{text}"
        );
    }
}
