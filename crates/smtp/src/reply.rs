//! What a server answers: three digits, perhaps an enhanced code (RFC 3463), and words.
//!
//! The digits decide. The words are for people; they can quote an address or a subject, so they are
//! kept only as [`ServerText`] and never logged.

use std::fmt;

use my_mail_net::ServerText;

use crate::error::BadAnswer;

/// The longest line of an answer, with its line end. RFC 5321 allows 512 bytes; some servers write
/// more.
const MAX_LINE: usize = 2 * 1024;
/// The most lines of one answer.
const MAX_LINES: usize = 100;
/// The most bytes of one answer.
const MAX_ANSWER: usize = 64 * 1024;

/// An enhanced status code (RFC 3463), such as `5.1.1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnhancedCode {
    /// 2 for success, 4 for a temporary failure, 5 for a permanent one.
    pub class: u8,
    /// What it is about: 1 an address, 2 a mailbox, 3 the server, 7 a policy.
    pub subject: u16,
    /// The detail.
    pub detail: u16,
}

impl EnhancedCode {
    /// Reads the code at the start of a line and returns what follows it.
    fn split(line: &[u8]) -> Option<(Self, &[u8])> {
        let end = line
            .iter()
            .position(u8::is_ascii_whitespace)
            .unwrap_or(line.len());
        let (word, rest) = line.split_at(end);
        let mut numbers = word.split(|b| *b == b'.').map(|part| {
            let is_number = matches!(part.len(), 1..=3) && part.iter().all(u8::is_ascii_digit);
            is_number.then(|| part.iter().fold(0, |n, b| n * 10 + u16::from(b - b'0')))
        });
        let mut number = || numbers.next().flatten();
        let (class, subject, detail) = (number()?, number()?, number()?);
        if numbers.next().is_some() {
            return None;
        }
        let class = u8::try_from(class)
            .ok()
            .filter(|c| matches!(c, 2 | 4 | 5))?;
        let code = Self {
            class,
            subject,
            detail,
        };
        Some((code, rest))
    }
}

impl fmt::Display for EnhancedCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.class, self.subject, self.detail)
    }
}

/// A server's answer, for the caller. `Display` gives its codes, never its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    code: u16,
    enhanced: Option<EnhancedCode>,
    text: ServerText,
}

impl Reply {
    /// The three digits, 200 to 599.
    #[must_use]
    pub fn code(&self) -> u16 {
        self.code
    }

    /// The enhanced code, when the server gave one that agrees with the three digits.
    #[must_use]
    pub fn enhanced(&self) -> Option<EnhancedCode> {
        self.enhanced
    }

    /// The server's own words, for the "Details" the user opens. Never for a log.
    #[must_use]
    pub fn text(&self) -> &ServerText {
        &self.text
    }

    /// Whether the server refuses only for now (`4xx`).
    #[must_use]
    pub fn is_temporary(&self) -> bool {
        self.code / 100 == 4
    }

    /// Whether the server says that the message is too large (`552`, `x.3.4`, or `x.2.3`: longer than is allowed here).
    #[must_use]
    pub fn is_too_large(&self) -> bool {
        match self.enhanced {
            Some(code) => matches!((code.subject, code.detail), (3, 4) | (2, 3)),
            None => self.code == 552,
        }
    }
}

impl fmt::Display for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.code)?;
        if let Some(enhanced) = self.enhanced {
            write!(f, " {enhanced}")?;
        }
        Ok(())
    }
}

/// What an answer means by its first digit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `2xx`: done.
    Yes,
    /// `3xx`: go on.
    GoOn,
    /// `4xx` or `5xx`: no.
    No,
}

/// A complete answer as it came, its line ends taken off.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) code: u16,
    /// What stands behind the digits, line by line; never empty.
    pub(crate) lines: Vec<Vec<u8>>,
}

impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Answer({}, {} lines)", self.code, self.lines.len())
    }
}

impl Answer {
    pub(crate) fn kind(&self) -> Kind {
        match self.code / 100 {
            2 => Kind::Yes,
            3 => Kind::GoOn,
            _ => Kind::No,
        }
    }

    /// Whether the server says that it closes the connection.
    pub(crate) fn is_goodbye(&self) -> bool {
        self.code == 421
    }

    pub(crate) fn into_reply(self) -> Reply {
        let agrees = |code: EnhancedCode| u16::from(code.class) == self.code / 100;
        let mut enhanced = None;
        let mut text = Vec::new();
        for line in &self.lines {
            let words = match EnhancedCode::split(line) {
                // Every line of an answer repeats its code.
                Some((code, rest)) if agrees(code) && enhanced.is_none_or(|e| e == code) => {
                    enhanced = Some(code);
                    rest
                }
                _ => line,
            };
            text.extend_from_slice(words);
            text.push(b' ');
        }
        Reply {
            code: self.code,
            enhanced,
            text: ServerText::new(&text),
        }
    }
}

/// Puts answers together from whatever pieces the network delivers.
#[derive(Default)]
pub(crate) struct ReplyReader {
    unread: Vec<u8>,
    /// How much of `unread` is known to have no line end.
    searched: usize,
    code: Option<u16>,
    lines: Vec<Vec<u8>>,
    size: usize,
}

impl ReplyReader {
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.unread.extend_from_slice(bytes);
    }

    /// Whether nothing was received that has not been handed out.
    pub(crate) fn is_empty(&self) -> bool {
        self.unread.is_empty() && self.code.is_none()
    }

    /// What was received behind the last complete line.
    pub(crate) fn unread(&self) -> &[u8] {
        &self.unread
    }

    /// The next complete answer. After an error the reader is of no use any more: where the next
    /// answer begins is not known.
    pub(crate) fn next(&mut self) -> Result<Option<Answer>, BadAnswer> {
        loop {
            let found = self.unread[self.searched..]
                .iter()
                .position(|b| *b == b'\n')
                .map(|at| self.searched + at + 1);
            let end = found.unwrap_or(self.unread.len());
            if end > MAX_LINE || self.size + end > MAX_ANSWER {
                return Err(BadAnswer::TooLong);
            }
            if found.is_none() {
                self.searched = end;
                return Ok(None);
            }
            let line: Vec<u8> = self.unread.drain(..end).collect();
            self.searched = 0;
            self.size += end;
            if let Some(answer) = self.line(&line[..end - 1])? {
                return Ok(Some(answer));
            }
        }
    }

    fn line(&mut self, line: &[u8]) -> Result<Option<Answer>, BadAnswer> {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let (digits, rest) = line.split_at_checked(3).ok_or(BadAnswer::NotAnAnswer)?;
        if !matches!(digits[0], b'2'..=b'5') || !digits.iter().all(u8::is_ascii_digit) {
            return Err(BadAnswer::NotAnAnswer);
        }
        let code = digits.iter().fold(0, |n, b| n * 10 + u16::from(b - b'0'));
        let (is_last, text) = match rest.split_first() {
            None => (true, rest),
            Some((b' ', text)) => (true, text),
            Some((b'-', text)) => (false, text),
            Some(_) => return Err(BadAnswer::NotAnAnswer),
        };
        if *self.code.get_or_insert(code) != code {
            return Err(BadAnswer::MixedCodes);
        }
        self.lines.push(text.to_vec());
        if is_last {
            self.code = None;
            self.size = 0;
            let lines = std::mem::take(&mut self.lines);
            return Ok(Some(Answer { code, lines }));
        }
        if self.lines.len() >= MAX_LINES {
            return Err(BadAnswer::TooLong);
        }
        Ok(None)
    }
}

#[cfg(test)]
pub(crate) fn answer(text: &str) -> Answer {
    let mut reader = ReplyReader::default();
    reader.push(text.as_bytes());
    reader.push(b"\r\n");
    reader.next().unwrap().unwrap()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn read(input: &[u8], step: usize) -> Result<Vec<Answer>, BadAnswer> {
        let mut reader = ReplyReader::default();
        let mut answers = Vec::new();
        for piece in input.chunks(step) {
            reader.push(piece);
            while let Some(answer) = reader.next()? {
                answers.push(answer);
            }
        }
        Ok(answers)
    }

    #[test]
    fn answers_of_one_and_many_lines_are_read() {
        let answers = read(b"220 ready\r\n250-a\r\n250-\r\n250 b\r\n354\r\n250 \n", 1).unwrap();
        let seen: Vec<_> = answers
            .iter()
            .map(|a| (a.code, a.kind(), a.lines.len()))
            .collect();
        assert_eq!(
            seen,
            [
                (220, Kind::Yes, 1),
                (250, Kind::Yes, 3),
                (354, Kind::GoOn, 1),
                (250, Kind::Yes, 1)
            ]
        );
        assert_eq!(answers[1].lines, [&b"a"[..], b"", b"b"]);
    }

    #[test]
    fn what_is_no_answer_is_refused() {
        for (input, problem) in [
            (&b"\r\n"[..], BadAnswer::NotAnAnswer),
            (b"25\r\n", BadAnswer::NotAnAnswer),
            (b"150 x\r\n", BadAnswer::NotAnAnswer),
            (b"650 x\r\n", BadAnswer::NotAnAnswer),
            (b"2x0 x\r\n", BadAnswer::NotAnAnswer),
            (b"2500 x\r\n", BadAnswer::NotAnAnswer),
            (b"HTTP/1.1 400 Bad\r\n", BadAnswer::NotAnAnswer),
            (b"250-a\r\n550 b\r\n", BadAnswer::MixedCodes),
        ] {
            assert_eq!(read(input, 7).unwrap_err(), problem, "{input:?}");
        }
    }

    #[test]
    fn the_limits_hold_at_their_edges() {
        let line = |len: usize| [b"250 ", &vec![b'a'; len - 6][..], b"\r\n"].concat();
        assert_eq!(read(&line(MAX_LINE), 100).unwrap().len(), 1);
        assert_eq!(read(&line(MAX_LINE + 1), 100), Err(BadAnswer::TooLong));
        // A line that never ends is not waited for.
        assert_eq!(read(&[b'2'; MAX_LINE + 1], 1), Err(BadAnswer::TooLong));

        let lines = |count: usize| [&b"250-a\r\n".repeat(count - 1)[..], b"250 a\r\n"].concat();
        assert_eq!(
            read(&lines(MAX_LINES), 9).unwrap()[0].lines.len(),
            MAX_LINES
        );
        assert_eq!(read(&lines(MAX_LINES + 1), 9), Err(BadAnswer::TooLong));

        let large = [b"250-", &[b'a'; 2_000][..], b"\r\n"].concat().repeat(40);
        assert_eq!(read(&large, 4_096), Err(BadAnswer::TooLong));
        // The limits are for one answer, not for all of them.
        assert_eq!(read(&line(2_000).repeat(100), 4_096).unwrap().len(), 100);
    }

    #[test]
    fn enhanced_codes_are_read_when_they_agree() {
        let reply = answer("550-5.1.1 No ann@example.org\r\n550 5.1.1 here").into_reply();
        assert_eq!(reply.to_string(), "550 5.1.1");
        assert_eq!(reply.text().for_user(), "No ann@example.org here");
        assert!(!format!("{reply:?}").contains("ann"));
        assert!(!reply.is_temporary() && !reply.is_too_large());

        for (text, shown, words) in [
            ("450 5.1.1 later", "450", "5.1.1 later"),
            ("550 5.1 no", "550", "5.1 no"),
            ("550 5.1.1.1 no", "550", "5.1.1.1 no"),
            ("550 5.1.1000 no", "550", "5.1.1000 no"),
            ("354 3.1.1 go", "354", "3.1.1 go"),
            ("250 2.0.0", "250 2.0.0", ""),
            ("250", "250", ""),
        ] {
            let reply = answer(text).into_reply();
            assert_eq!(reply.to_string(), shown);
            assert_eq!(reply.text().for_user(), words);
        }
        assert!(answer("451 4.3.0 later").into_reply().is_temporary());
    }

    #[test]
    fn too_large_is_told_from_a_full_mailbox() {
        assert!(answer("552 too big").into_reply().is_too_large());
        assert!(answer("554 5.3.4 too big").into_reply().is_too_large());
        assert!(answer("552 5.2.3 too long").into_reply().is_too_large());
        assert!(!answer("552 5.2.2 mailbox full").into_reply().is_too_large());
    }

    proptest! {
        #[test]
        fn pieces_make_no_difference(
            lines in proptest::collection::vec(prop_oneof![
                "[2-5][0-9]{2}[ -][ -~]{0,20}\r\n", Just("250-a\r\n".to_owned()),
                Just("250 a\r\n".to_owned()), "[ -~]{0,5}\r?\n",
            ], 0..12),
            step in 1_usize..30,
        ) {
            let input = lines.concat();
            prop_assert_eq!(read(input.as_bytes(), step), read(input.as_bytes(), usize::MAX));
        }

        #[test]
        fn no_bytes_make_it_panic(input in proptest::collection::vec(any::<u8>(), 0..3_000), step in 1_usize..500) {
            let _ = read(&input, step).map(|answers| {
                answers.into_iter().map(Answer::into_reply).for_each(drop);
            });
        }
    }
}
