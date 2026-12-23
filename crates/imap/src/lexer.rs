//! Cutting a server's bytes into answers and reading an answer piece by piece.
//!
//! [`Framer`] takes bytes as they arrive, in any portions, and gives whole answers: a line, or a
//! line with literals in it. It keeps what it has seen of an answer and never looks at a byte twice,
//! so a server that sends one byte at a time costs no more than one that sends everything at once.
//! [`Cursor`] reads the values inside an answer. Neither recurses, whatever the nesting.

use std::borrow::Cow;

/// The longest line of an ordinary answer.
const LINE_LIMIT: usize = 64 * 1024;
/// The longest line of an answer that lists messages: UIDs of a large folder, the structure of a mail.
const LONG_LINE_LIMIT: usize = 1024 * 1024;
/// How much of an answer may be thrown away because it is too large, before the connection ends.
const SKIP_LIMIT: u64 = 128 * 1024 * 1024;
/// The most literals in one answer (a structure may write every file name as one).
const MAX_LITERALS: usize = 20_000;
/// How much of the end of a line is kept while it is skipped: enough for `{4294967295}` and CR.
const TAIL: usize = 32;

/// The server broke the protocol; the connection is of no use any more. What it sent is not
/// repeated: it could be part of a mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the server broke the protocol: {0}")]
pub struct Malformed(pub &'static str);

/// A part of an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece {
    /// Text of a line, without its line break and without the mark of a literal.
    Line(Vec<u8>),
    /// A literal.
    Literal(Vec<u8>),
}

/// What the framer found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Frame {
    /// A whole answer.
    Answer(Vec<Piece>),
    /// A `FETCH` too large to be read; it was thrown away as it came, and the connection goes on.
    /// Anybody can send a mail with a monstrous header, and that must not keep the rest of the
    /// folder away.
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Line,
    Literal { left: usize },
    SkipLine,
    SkipLiteral { left: u64 },
}

/// What kind of answer a line begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `OK`, `NO`, `BAD`, `BYE`, `PREAUTH`, tagged or not, and `+`: free text up to the line's end, in
    /// which `{5}` means nothing.
    Text,
    Fetch,
    Long,
    Other,
}

/// Cuts bytes into answers.
#[derive(Debug)]
pub(crate) struct Framer {
    mode: Mode,
    line: Vec<u8>,
    pieces: Vec<Piece>,
    kind: Option<Kind>,
    /// Bytes kept in `pieces`, literals only.
    literal_bytes: usize,
    literals: usize,
    skipped: u64,
    literal_limit: usize,
}

impl Default for Framer {
    fn default() -> Self {
        Self {
            mode: Mode::Line,
            line: Vec::new(),
            pieces: Vec::new(),
            kind: None,
            literal_bytes: 0,
            literals: 0,
            skipped: 0,
            literal_limit: LINE_LIMIT,
        }
    }
}

impl Framer {
    /// Sets the largest literal the running command can call for.
    pub(crate) fn expect_literals(&mut self, largest: usize) {
        self.literal_limit = largest.max(LINE_LIMIT);
    }

    /// Takes bytes from the front of `input` until an answer is whole. Returns how many it took and
    /// the answer; without one, all of the input was taken.
    pub(crate) fn take(&mut self, input: &[u8]) -> Result<(usize, Option<Frame>), Malformed> {
        let mut used = 0;
        while used < input.len() {
            let rest = &input[used..];
            match self.mode {
                Mode::Line | Mode::SkipLine => {
                    let end = rest.iter().position(|b| *b == b'\n');
                    let part = &rest[..end.map_or(rest.len(), |at| at + 1)];
                    used += part.len();
                    if self.mode == Mode::Line {
                        self.line.extend_from_slice(part);
                    } else {
                        self.skip_line(part)?;
                    }
                    if self.mode == Mode::Line {
                        self.check_line()?;
                    }
                    if end.is_some()
                        && let Some(frame) = self.end_line()?
                    {
                        return Ok((used, Some(frame)));
                    }
                }
                Mode::Literal { left } => {
                    let part = &rest[..left.min(rest.len())];
                    used += part.len();
                    if let Some(Piece::Literal(bytes)) = self.pieces.last_mut() {
                        bytes.extend_from_slice(part);
                    }
                    self.mode = match left - part.len() {
                        0 => Mode::Line,
                        left => Mode::Literal { left },
                    };
                }
                Mode::SkipLiteral { left } => {
                    let part =
                        usize::try_from(left).map_or(rest.len(), |left| left.min(rest.len()));
                    used += part;
                    self.mode = match left - part as u64 {
                        0 => Mode::SkipLine,
                        left => Mode::SkipLiteral { left },
                    };
                }
            }
        }
        Ok((used, None))
    }

    fn kind(&mut self) -> Kind {
        // Known for good once the first line has more than any first two words need.
        if let Some(kind) = self.kind {
            return kind;
        }
        let first = match self.pieces.first() {
            Some(Piece::Line(line)) => line.as_slice(),
            _ => self.line.as_slice(),
        };
        let kind = kind_of(first);
        if first.len() > 64 || !self.pieces.is_empty() {
            self.kind = Some(kind);
        }
        kind
    }

    fn check_line(&mut self) -> Result<(), Malformed> {
        let text: usize = self.line.len();
        if text <= LINE_LIMIT {
            return Ok(());
        }
        match self.kind() {
            Kind::Fetch if text > LONG_LINE_LIMIT => {
                self.start_skipping();
                Ok(())
            }
            Kind::Long if text > LONG_LINE_LIMIT => Err(Malformed("a line is too long")),
            Kind::Fetch | Kind::Long => Ok(()),
            Kind::Text | Kind::Other => Err(Malformed("a line is too long")),
        }
    }

    fn start_skipping(&mut self) {
        let tail = self.line.len().saturating_sub(TAIL);
        self.line.drain(..tail);
        self.line.shrink_to(TAIL);
        self.pieces = Vec::new();
        self.literal_bytes = 0;
        self.mode = Mode::SkipLine;
    }

    fn skip_line(&mut self, part: &[u8]) -> Result<(), Malformed> {
        self.count_skipped(part.len() as u64)?;
        let keep = &part[part.len().saturating_sub(TAIL)..];
        self.line.extend_from_slice(keep);
        let tail = self.line.len().saturating_sub(TAIL);
        self.line.drain(..tail);
        Ok(())
    }

    fn count_skipped(&mut self, bytes: u64) -> Result<(), Malformed> {
        self.skipped = self.skipped.saturating_add(bytes);
        if self.skipped > SKIP_LIMIT {
            return Err(Malformed("an answer is too large"));
        }
        Ok(())
    }

    /// The line is complete: it ends the answer or announces a literal.
    fn end_line(&mut self) -> Result<Option<Frame>, Malformed> {
        self.line.pop();
        if self.line.last() == Some(&b'\r') {
            self.line.pop();
        }
        let skipping = self.mode == Mode::SkipLine;
        let kind = if skipping { Kind::Fetch } else { self.kind() };
        let announced = if kind == Kind::Text {
            None
        } else {
            announced_literal(&self.line)?
        };
        let Some((mark, size)) = announced else {
            let line = std::mem::take(&mut self.line);
            let mut pieces = std::mem::take(&mut self.pieces);
            let literal_limit = self.literal_limit;
            *self = Self::default();
            self.literal_limit = literal_limit;
            if skipping {
                return Ok(Some(Frame::Skipped));
            }
            pieces.push(Piece::Line(line));
            return Ok(Some(Frame::Answer(pieces)));
        };
        self.literals += 1;
        if skipping {
            self.count_skipped(size)?;
            self.line.clear();
            self.mode = if size == 0 {
                Mode::SkipLine
            } else {
                Mode::SkipLiteral { left: size }
            };
            return Ok(None);
        }
        // All literals of one answer share the limit of one large one and some room for names. Lines
        // between literals count as well: they add up in the same way.
        let room = (self.literal_limit + LONG_LINE_LIMIT).saturating_sub(self.literal_bytes);
        let wanted = usize::try_from(size).ok().filter(|size| {
            *size <= self.literal_limit
                && size.saturating_add(self.line.len()) <= room
                && self.literals <= MAX_LITERALS
        });
        let Some(size) = wanted else {
            if kind != Kind::Fetch {
                return Err(Malformed("a literal is too large"));
            }
            self.count_skipped(size)?;
            self.start_skipping();
            self.line.clear();
            self.mode = Mode::SkipLiteral { left: size };
            return Ok(None);
        };
        self.line.truncate(mark);
        self.literal_bytes += size + self.line.len();
        self.pieces
            .push(Piece::Line(std::mem::take(&mut self.line)));
        // The size is the server's word: room is made as the bytes come.
        self.pieces
            .push(Piece::Literal(Vec::with_capacity(size.min(LINE_LIMIT))));
        if size > 0 {
            self.mode = Mode::Literal { left: size };
        }
        Ok(None)
    }
}

fn kind_of(line: &[u8]) -> Kind {
    let mut words = line.split(|b| *b == b' ');
    let first = words.next().unwrap_or_default();
    let second = words.next().unwrap_or_default();
    let is = |word: &str| second.eq_ignore_ascii_case(word.as_bytes());
    if first != b"*" {
        return Kind::Text;
    }
    if ["OK", "NO", "BAD", "BYE", "PREAUTH"].into_iter().any(is) {
        return Kind::Text;
    }
    if ["SEARCH", "ESEARCH", "VANISHED"].into_iter().any(is) {
        return Kind::Long;
    }
    let third = words.next().unwrap_or_default();
    if !second.is_empty()
        && second.iter().all(u8::is_ascii_digit)
        && third.eq_ignore_ascii_case(b"FETCH")
    {
        return Kind::Fetch;
    }
    Kind::Other
}

/// A literal's mark at the end of a line (`{123}`, or `~{123}` for one that may hold NUL): where it
/// begins, and the size.
fn announced_literal(line: &[u8]) -> Result<Option<(usize, u64)>, Malformed> {
    let Some(inner) = line.strip_suffix(b"}") else {
        return Ok(None);
    };
    let digits = inner
        .iter()
        .rev()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let open = inner.len() - digits;
    if digits == 0 || open == 0 || inner[open - 1] != b'{' {
        return Ok(None);
    }
    let size = std::str::from_utf8(&inner[open..])
        .ok()
        .and_then(|text| text.parse().ok())
        .ok_or(Malformed("a literal is too large"))?;
    let mut mark = open - 1;
    if mark > 0 && line[mark - 1] == b'~' {
        mark -= 1;
    }
    Ok(Some((mark, size)))
}

/// A string of an answer, borrowed unless it had escaped characters.
pub(crate) type Text<'a> = Cow<'a, [u8]>;

/// Reads the values of an answer from left to right.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cursor<'a> {
    pieces: &'a [Piece],
    /// Where in the first piece; always 0 before a literal.
    at: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(pieces: &'a [Piece]) -> Self {
        let mut cursor = Self { pieces, at: 0 };
        cursor.settle();
        cursor
    }

    /// Steps over line pieces that are used up.
    fn settle(&mut self) {
        while let Some(Piece::Line(line)) = self.pieces.first() {
            if self.at < line.len() || self.pieces.len() == 1 {
                return;
            }
            self.pieces = &self.pieces[1..];
            self.at = 0;
        }
    }

    /// What is left of the line up to the next literal.
    pub(crate) fn line(&self) -> &'a [u8] {
        match self.pieces.first() {
            Some(Piece::Line(line)) => line.get(self.at..).unwrap_or_default(),
            _ => &[],
        }
    }

    fn advance(&mut self, bytes: usize) {
        self.at += bytes;
        self.settle();
    }

    /// The next byte of the line; `None` before a literal and at the end.
    pub(crate) fn peek(&self) -> Option<u8> {
        self.line().first().copied()
    }

    pub(crate) fn at_literal(&self) -> bool {
        matches!(self.pieces.first(), Some(Piece::Literal(_)))
    }

    pub(crate) fn is_at_end(&self) -> bool {
        self.line().is_empty() && !self.at_literal()
    }

    /// Takes `byte` if it is next.
    pub(crate) fn eat(&mut self, byte: u8) -> bool {
        let next = self.peek() == Some(byte);
        if next {
            self.advance(1);
        }
        next
    }

    pub(crate) fn expect(&mut self, byte: u8, problem: &'static str) -> Result<(), Malformed> {
        if self.eat(byte) {
            Ok(())
        } else {
            Err(Malformed(problem))
        }
    }

    /// Takes any number of spaces: some servers write two, or one before a bracket.
    pub(crate) fn spaces(&mut self) {
        let count = self.line().iter().take_while(|b| **b == b' ').count();
        self.advance(count);
    }

    /// A word up to a space, a parenthesis or a quotation mark. More than the grammar's atom:
    /// flags, numbers and names of any server.
    pub(crate) fn atom(&mut self) -> Result<&'a [u8], Malformed> {
        let line = self.line();
        let end = line
            .iter()
            .position(|b| matches!(b, b' ' | b'(' | b')' | b'"'))
            .unwrap_or(line.len());
        if end == 0 {
            return Err(Malformed("a word is missing"));
        }
        self.advance(end);
        Ok(&line[..end])
    }

    /// The name of a `FETCH` item, up to a space, with the section in brackets if it has one.
    pub(crate) fn item_name(&mut self) -> Result<(&'a [u8], Option<Vec<u8>>), Malformed> {
        let line = self.line();
        let end = line
            .iter()
            .position(|b| matches!(b, b' ' | b'(' | b')' | b'"' | b'['))
            .unwrap_or(line.len());
        if end == 0 {
            return Err(Malformed("a word is missing"));
        }
        self.advance(end);
        if !self.eat(b'[') {
            return Ok((&line[..end], None));
        }
        let mut section = Vec::new();
        loop {
            match self.peek() {
                Some(b']') => {
                    self.advance(1);
                    return Ok((&line[..end], Some(section)));
                }
                Some(b'"') => section.extend_from_slice(&self.string()?),
                Some(byte) => {
                    section.push(byte);
                    self.advance(1);
                }
                None if self.at_literal() => section.extend_from_slice(&self.string()?),
                None => return Err(Malformed("a section does not end")),
            }
        }
    }

    /// A quoted string or a literal.
    pub(crate) fn string(&mut self) -> Result<Text<'a>, Malformed> {
        if let Some(Piece::Literal(bytes)) = self.pieces.first() {
            self.pieces = &self.pieces[1..];
            self.at = 0;
            self.settle();
            return Ok(Cow::Borrowed(bytes));
        }
        let line = self.line();
        if line.first() != Some(&b'"') {
            return Err(Malformed("a string is missing"));
        }
        let mut owned: Option<Vec<u8>> = None;
        let mut at = 1;
        loop {
            match line.get(at) {
                None => return Err(Malformed("a string does not end")),
                Some(b'"') => {
                    self.advance(at + 1);
                    return Ok(owned.map_or(Cow::Borrowed(&line[1..at]), Cow::Owned));
                }
                Some(b'\\') if at + 1 < line.len() => {
                    owned
                        .get_or_insert_with(|| line[1..at].to_vec())
                        .push(line[at + 1]);
                    at += 2;
                }
                Some(byte) => {
                    if let Some(owned) = &mut owned {
                        owned.push(*byte);
                    }
                    at += 1;
                }
            }
        }
    }

    /// A string or a word. `NIL` is a word here.
    pub(crate) fn astring(&mut self) -> Result<Text<'a>, Malformed> {
        if self.at_literal() || self.peek() == Some(b'"') {
            self.string()
        } else {
            self.atom().map(Cow::Borrowed)
        }
    }

    /// A string, or nothing for `NIL`.
    pub(crate) fn nstring(&mut self) -> Result<Option<Text<'a>>, Malformed> {
        if self.at_literal() || self.peek() == Some(b'"') {
            return self.string().map(Some);
        }
        let word = self.atom()?;
        Ok((!word.eq_ignore_ascii_case(b"NIL")).then_some(Cow::Borrowed(word)))
    }

    pub(crate) fn number(&mut self) -> Result<u64, Malformed> {
        number(self.atom()?).ok_or(Malformed("a number is missing or out of range"))
    }

    pub(crate) fn number32(&mut self) -> Result<u32, Malformed> {
        self.number()?
            .try_into()
            .map_err(|_| Malformed("a number is missing or out of range"))
    }

    /// Steps over one value of any kind, however deeply nested.
    pub(crate) fn skip_value(&mut self) -> Result<(), Malformed> {
        let mut depth = 0_usize;
        loop {
            self.spaces();
            if self.eat(b'(') {
                depth += 1;
            } else if self.peek() == Some(b')') {
                if depth == 0 {
                    return Err(Malformed("a value is missing"));
                }
                self.advance(1);
                depth -= 1;
            } else {
                self.astring()?;
            }
            if depth == 0 {
                return Ok(());
            }
        }
    }
}

pub(crate) fn number(digits: &[u8]) -> Option<u64> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

#[cfg(test)]
pub(crate) fn pieces(answer: &[u8]) -> Vec<Piece> {
    let mut framer = Framer::default();
    framer.expect_literals(LONG_LINE_LIMIT);
    match framer.take(answer) {
        Ok((used, Some(Frame::Answer(pieces)))) if used == answer.len() => pieces,
        other => panic!("not one answer: {other:?}"),
    }
}

/// The values of a line that is no answer by itself, for the tests of what reads values.
#[cfg(test)]
pub(crate) fn values(line: &[u8]) -> Vec<Piece> {
    let mut pieces = pieces(&[b"* 1 FETCH ", line].concat());
    if let Some(Piece::Line(first)) = pieces.first_mut() {
        first.drain(..10);
    }
    pieces
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn frames(input: &[u8], step: usize) -> Result<Vec<Frame>, Malformed> {
        let mut framer = Framer::default();
        let mut found = Vec::new();
        for portion in input.chunks(step.max(1)) {
            let mut at = 0;
            while at < portion.len() {
                let (used, frame) = framer.take(&portion[at..])?;
                at += used;
                found.extend(frame);
            }
        }
        Ok(found)
    }

    fn line(text: &str) -> Piece {
        Piece::Line(text.into())
    }

    #[test]
    fn answers_are_cut_at_line_ends_and_literals() {
        let input =
            b"* OK hello {5}\r\n* LIST () \"/\" {5}\r\nIn\r\nb x\r\nA1 OK done {3}\r\n+ go {1}\n";
        for step in 1..=input.len() {
            assert_eq!(
                frames(input, step).unwrap(),
                [
                    Frame::Answer(vec![line("* OK hello {5}")]),
                    Frame::Answer(vec![
                        line("* LIST () \"/\" "),
                        Piece::Literal(b"In\r\nb".to_vec()),
                        line(" x"),
                    ]),
                    Frame::Answer(vec![line("A1 OK done {3}")]),
                    Frame::Answer(vec![line("+ go {1}")]),
                ]
            );
        }
    }

    #[test]
    fn empty_and_binary_literals() {
        assert_eq!(
            frames(b"* 1 FETCH (BODY[] ~{0}\r\n)\r\n", 1000).unwrap(),
            [Frame::Answer(vec![
                line("* 1 FETCH (BODY[] "),
                Piece::Literal(Vec::new()),
                line(")"),
            ])]
        );
    }

    #[test]
    fn a_literal_larger_than_asked_for_is_refused_or_skipped() {
        let other = b"* LIST () \"/\" {4294967295}\r\n";
        assert!(frames(other, 7).is_err());
        assert!(frames(b"* LIST () \"/\" {99999999999999999999999}\r\n", 7).is_err());
        assert!(frames(b"* 1 FETCH (BODY[] {4294967295}\r\n", 7).is_err());

        let mut fetch = b"* 1 FETCH (BODY[] {70000}\r\n".to_vec();
        fetch.extend(vec![b'x'; 70_000]);
        fetch.extend(b" X {3}\r\nabc)\r\n* 2 EXISTS\r\n");
        for step in [1, 13, 100_000] {
            assert_eq!(
                frames(&fetch, step).unwrap(),
                [Frame::Skipped, Frame::Answer(vec![line("* 2 EXISTS")])]
            );
        }
    }

    #[test]
    fn long_lines() {
        let long = |start: &str, len: usize| {
            let mut text = start.as_bytes().to_vec();
            text.resize(start.len() + len, b'1');
            text.extend(b"\r\n* 2 EXISTS\r\n");
            text
        };
        assert!(frames(&long("* LIST ", LINE_LIMIT), 999).is_err());
        assert!(frames(&long("A1 OK ", LINE_LIMIT), 999).is_err());
        assert_eq!(
            frames(&long("* SEARCH ", LINE_LIMIT), 999).unwrap().len(),
            2
        );
        assert!(frames(&long("* SEARCH ", LONG_LINE_LIMIT), 999).is_err());
        let fetch = frames(&long("* 7 FETCH (", LONG_LINE_LIMIT), 999).unwrap();
        assert_eq!(fetch[0], Frame::Skipped);
        assert_eq!(fetch.len(), 2);
        // Without an end, the memory and the patience are bounded.
        let mut framer = Framer::default();
        framer.take(b"* 7 FETCH (").unwrap();
        let block = vec![b'x'; 1024 * 1024];
        let end = (0..200).find_map(|_| framer.take(&block).err());
        assert_eq!(end, Some(Malformed("an answer is too large")));
        assert!(framer.line.capacity() <= 2 * LONG_LINE_LIMIT + block.len());
    }

    #[test]
    fn many_small_literals_share_one_limit() {
        let mut answer = b"* 1 FETCH (X (".to_vec();
        for _ in 0..40 {
            answer.extend(b"{60000}\r\n");
            answer.extend(vec![b'x'; 60_000]);
            answer.push(b' ');
        }
        answer.extend(b"))\r\n");
        assert_eq!(frames(&answer, 4096).unwrap(), [Frame::Skipped]);
        let mut names = b"* LIST (".to_vec();
        for _ in 0..=MAX_LITERALS {
            names.extend(b"{0}\r\n");
        }
        assert!(frames(&names, 4096).is_err());
    }

    #[test]
    fn values_are_read() {
        let pieces =
            values(b"word \"a\\\"b\\\\c\" NIL {3}\r\nx\r\n 42 (1 (2 \"(\") {1}\r\n() end\r\n");
        let mut cursor = Cursor::new(&pieces);
        assert_eq!(cursor.atom().unwrap(), b"word");
        cursor.spaces();
        assert_eq!(cursor.string().unwrap().as_ref(), b"a\"b\\c");
        cursor.spaces();
        assert_eq!(cursor.nstring().unwrap(), None);
        cursor.spaces();
        assert!(cursor.at_literal());
        assert_eq!(cursor.astring().unwrap().as_ref(), b"x\r\n");
        cursor.spaces();
        assert_eq!(cursor.number(), Ok(42));
        cursor.skip_value().unwrap();
        cursor.spaces();
        assert_eq!(cursor.atom().unwrap(), b"end");
        assert!(cursor.is_at_end());
        assert!(cursor.atom().is_err());
        assert!(cursor.skip_value().is_err());
    }

    #[test]
    fn broken_values_are_errors() {
        for (text, what) in [
            ("\"open", 0),
            ("\"open\\", 0),
            ("(1 2", 1),
            (")", 1),
            ("x[1", 2),
        ] {
            let pieces = [line(text)];
            let mut cursor = Cursor::new(&pieces);
            let failed = match what {
                0 => cursor.string().is_err(),
                1 => cursor.skip_value().is_err(),
                _ => cursor.item_name().is_err(),
            };
            assert!(failed, "{text}");
        }
        for text in ["-1", "1a", "", "18446744073709551616"] {
            assert_eq!(number(text.as_bytes()), None);
        }
        let large = [line("4294967296")];
        assert!(Cursor::new(&large).number32().is_err());
    }

    #[test]
    fn a_hundred_thousand_brackets_are_no_problem() {
        let mut text = vec![b'('; 100_000];
        text.extend(vec![b')'; 100_000]);
        let pieces = [Piece::Line(text)];
        let mut cursor = Cursor::new(&pieces);
        cursor.skip_value().unwrap();
        assert!(cursor.is_at_end());
    }

    #[test]
    fn section_names() {
        let pieces = values(b"BODY[HEADER.FIELDS (\"Date\" {2}\r\nTo)]<0> x\r\n");
        let mut cursor = Cursor::new(&pieces);
        let (name, section) = cursor.item_name().unwrap();
        assert_eq!(name, b"BODY");
        assert_eq!(section.unwrap(), b"HEADER.FIELDS (Date To)");
        assert_eq!(cursor.atom().unwrap(), b"<0>");
    }

    proptest! {
        #[test]
        fn portions_make_no_difference(
            input in proptest::collection::vec(
                prop_oneof![
                    Just(b"* 1 FETCH (".to_vec()), Just(b"{3}\r\n".to_vec()), Just(b"\r\n".to_vec()),
                    Just(b"* OK ".to_vec()), Just(b"\"".to_vec()), Just(b"~{0}\r\n".to_vec()),
                    proptest::collection::vec(any::<u8>(), 0..12),
                ],
                0..24,
            ),
            step in 1_usize..40,
        ) {
            let input = input.concat();
            prop_assert_eq!(frames(&input, step), frames(&input, usize::MAX));
        }
    }
}
