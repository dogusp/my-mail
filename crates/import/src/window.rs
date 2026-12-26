//! A file read from the beginning to the end, with looks ahead: what the reader of mbox files reads from.
//!
//! It knows where the last line began, which is where the next message begins, and it ends the reading when somebody
//! says so. A look ahead that stays within what was read already costs nothing: the length some programs write into
//! each message makes the reader look there and back.

use std::fs::File;
use std::io::{self, BufRead, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::damage::{Signs, Watch};

const SIZE: usize = 256 * 1024;

/// How much is read at once where the reading only looks ahead: the reader looks at so much.
const AHEAD: usize = 8 * 1024;

/// See the module.
pub struct Window<'a, R = &'a File> {
    file: R,
    buffer: Vec<u8>,
    /// How much of the buffer is there, and how much was given out.
    filled: usize,
    at: usize,
    /// Where in the file the buffer begins.
    start: u64,
    /// Where the file stands.
    file_at: u64,
    length: u64,
    /// Where the line that was read last begins.
    line: Arc<AtomicU64>,
    /// Whether a new line begins at the next byte.
    is_line_start: bool,
    watch: Watch,
    /// Where the reading goes on after a look ahead. What is read there comes again, and may begin within a line.
    back: Option<u64>,
    /// What was read where the reading goes on, while it looks further ahead than that. Every message can ask for a look, and what
    /// is around them would be read anew each time.
    kept: Option<Kept>,
    /// The buffer for looking ahead, while it isn't in use.
    ahead: Vec<u8>,
    /// Set when nobody waits any more.
    stop: &'a AtomicBool,
}

struct Kept {
    buffer: Vec<u8>,
    filled: usize,
    at: usize,
    start: u64,
}

impl<'a, R: Read + Seek> Window<'a, R> {
    /// Reads `file` from `at` on.
    ///
    /// # Errors
    /// When that cannot be done.
    pub fn new(mut file: R, at: u64, stop: &'a AtomicBool) -> io::Result<Self> {
        let length = file.seek(SeekFrom::End(0))?;
        Ok(Self {
            file,
            buffer: vec![0; SIZE],
            filled: 0,
            at: 0,
            start: at,
            file_at: length,
            length,
            line: Arc::new(AtomicU64::new(at)),
            is_line_start: true,
            watch: Watch::default(),
            back: None,
            kept: None,
            ahead: Vec::new(),
            stop,
        })
    }

    /// Where the line that was read last begins, at any later time. After a message that is where the next one
    /// begins.
    #[must_use]
    pub fn last_line(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.line)
    }

    /// What is wrong with what was read, at any later time.
    pub(crate) fn signs(&self) -> Signs {
        self.watch.signs()
    }

    fn position(&self) -> u64 {
        self.start + self.at as u64
    }
}

impl<R: Read + Seek> BufRead for Window<'_, R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.at == self.filled {
            if self.stop.load(Ordering::Relaxed) {
                // Not `Interrupted`: that is tried again.
                return Err(io::Error::other("the reading was stopped"));
            }
            self.start += self.filled as u64;
            (self.at, self.filled) = (0, 0);
            if self.file_at != self.start {
                self.file.seek(SeekFrom::Start(self.start))?;
                self.file_at = self.start;
            }
            self.filled = self.file.read(&mut self.buffer)?;
            self.file_at += self.filled as u64;
        }
        Ok(&self.buffer[self.at..self.filled])
    }

    fn consume(&mut self, amount: usize) {
        let end = (self.at + amount).min(self.filled);
        let taken = &self.buffer[self.at..end];
        let Some((last, before)) = taken.split_last() else {
            return;
        };
        // Usually one line or a part of one; many at once when a whole message is copied.
        let inner = before.iter().rposition(|byte| *byte == b'\n');
        let begin = match inner {
            Some(inner) => Some(self.at + inner + 1),
            None => self.is_line_start.then_some(self.at),
        };
        if let Some(begin) = begin {
            self.line
                .store(self.start + begin as u64, Ordering::Relaxed);
        }
        self.is_line_start = *last == b'\n';
        if self.back.is_none() {
            self.watch.add(taken);
        }
        self.at = end;
    }
}

impl<R: Read + Seek> Read for Window<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let count = self.fill_buf()?.read(out)?;
        self.consume(count);
        Ok(count)
    }
}

impl<R: Read + Seek> Seek for Window<'_, R> {
    /// The reader of mbox files comes back to the beginning of a line only.
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to {
            SeekFrom::Start(to) => Some(to),
            SeekFrom::Current(by) => self.position().checked_add_signed(by),
            SeekFrom::End(by) => self.length.checked_add_signed(by),
        };
        let to = to.ok_or(io::ErrorKind::InvalidInput)?;
        if self.back == Some(to) {
            self.back = None;
            if let Some(kept) = self.kept.take() {
                self.ahead = std::mem::replace(&mut self.buffer, kept.buffer);
                (self.filled, self.at, self.start) = (kept.filled, kept.at, kept.start);
                self.is_line_start = true;
            }
        } else if self.back.is_none() && to > self.position() {
            self.back = Some(self.position());
        } else if self.back.is_none() && to < self.position() {
            self.watch.forget_line();
        }
        if to != self.position() {
            let within = to
                .checked_sub(self.start)
                .and_then(|within| usize::try_from(within).ok())
                .filter(|within| *within <= self.filled);
            if let Some(within) = within {
                self.at = within;
            } else {
                if self.back.is_some() && self.kept.is_none() {
                    let mut ahead = std::mem::take(&mut self.ahead);
                    ahead.resize(AHEAD, 0);
                    self.kept = Some(Kept {
                        buffer: std::mem::replace(&mut self.buffer, ahead),
                        filled: self.filled,
                        at: self.at,
                        start: self.start,
                    });
                }
                (self.start, self.at, self.filled) = (to, 0, 0);
            }
            self.is_line_start = true;
        }
        Ok(to)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use proptest::prelude::*;

    use super::*;

    static GO: AtomicBool = AtomicBool::new(false);

    #[test]
    fn it_knows_where_the_last_line_began() {
        let bytes = b"ab\ncde\n\nfg";
        let mut window = Window::new(Cursor::new(bytes), 0, &GO).unwrap();
        let line = window.last_line();
        let mut starts = Vec::new();
        let mut text = Vec::new();
        while window.read_until(b'\n', &mut text).unwrap() > 0 {
            starts.push(line.load(Ordering::Relaxed));
        }
        assert_eq!(starts, [0, 3, 7, 8]);
        assert_eq!(text, bytes);
        // In pieces, and several lines at once.
        let mut window = Window::new(Cursor::new(bytes), 3, &GO).unwrap();
        let line = window.last_line();
        let mut read = |count: usize| {
            window.read_exact(&mut vec![0; count]).unwrap();
            line.load(Ordering::Relaxed)
        };
        assert_eq!([read(1), read(1), read(3), read(1)], [3, 3, 7, 8]);
    }

    #[test]
    fn a_look_ahead_says_nothing() {
        let text = b"ab\nm 3@x Mon Mar 3 10:12:00 2014\nTo: x\nDate: y\n\0";
        let mut window = Window::new(Cursor::new(text), 0, &GO).unwrap();
        window.read_exact(&mut [0; 3]).unwrap();
        // First to the end, and then into the middle of a line, as the reader of mbox files does it.
        window.seek(SeekFrom::End(0)).unwrap();
        window.seek(SeekFrom::Start(5)).unwrap();
        window.read_to_end(&mut Vec::new()).unwrap();
        assert!(!window.signs().has_torn() && !window.signs().has_hole());
        window.seek(SeekFrom::Start(3)).unwrap();
        window.read_to_end(&mut Vec::new()).unwrap();
        assert!(window.signs().has_torn() && window.signs().has_hole());
    }

    #[test]
    fn lines_that_are_not_beside_each_other_say_nothing() {
        let mut window = Window::new(Cursor::new(b"To: x\nFrpm m\n"), 0, &GO).unwrap();
        window.read_to_end(&mut Vec::new()).unwrap();
        window.seek(SeekFrom::Start(0)).unwrap();
        window.read_exact(&mut [0; 6]).unwrap();
        assert!(!window.signs().has_nearly());
    }

    /// A file that counts what is read from it.
    struct Counted(Cursor<Vec<u8>>, std::rc::Rc<std::cell::Cell<usize>>);

    impl Read for Counted {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let count = self.0.read(out)?;
            self.1.set(self.1.get() + count);
            Ok(count)
        }
    }

    impl Seek for Counted {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }

    #[test]
    fn looking_ahead_does_not_read_everything_anew() {
        let read = std::rc::Rc::default();
        let bytes: Vec<u8> = (0..1_000_000_u32).map(|at| at.to_le_bytes()[1]).collect();
        let file = Counted(Cursor::new(bytes.clone()), std::rc::Rc::clone(&read));
        let mut window = Window::new(file, 0, &GO).unwrap();
        for at in 0..100_usize {
            let mut byte = [0; 10];
            window.read_exact(&mut byte).unwrap();
            assert_eq!(byte, bytes[at * 10..][..10]);
            window.seek(SeekFrom::End(0)).unwrap();
            window.seek(SeekFrom::Start(900_000)).unwrap();
            window.read_exact(&mut byte).unwrap();
            assert_eq!(byte, bytes[900_000..][..10]);
            let back = u64::try_from(at * 10 + 10).unwrap();
            assert_eq!(window.seek(SeekFrom::Start(back)).unwrap(), back);
        }
        assert!(read.get() <= SIZE + 100 * AHEAD, "{}", read.get());
    }

    #[test]
    fn where_it_goes_to_a_line_begins() {
        let mut window = Window::new(Cursor::new(b"ab\ncde\n"), 0, &GO).unwrap();
        let line = window.last_line();
        window.read_exact(&mut [0; 1]).unwrap();
        window.seek(SeekFrom::Start(3)).unwrap();
        window.read_exact(&mut [0; 1]).unwrap();
        assert_eq!(line.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn it_ends_when_somebody_says_so() {
        let stop = AtomicBool::new(false);
        let bytes = vec![b'x'; 3 * SIZE];
        let mut window = Window::new(Cursor::new(&bytes), 0, &stop).unwrap();
        window.read_exact(&mut [0; 10]).unwrap();
        stop.store(true, Ordering::Relaxed);
        let mut rest = Vec::new();
        assert!(window.read_to_end(&mut rest).is_err());
        assert!(rest.len() < SIZE);
    }

    proptest! {
        /// It reads what is there, wherever it is told to go.
        #[test]
        fn seeking_changes_nothing(moves in proptest::collection::vec((0..700_000_i64, 0..3_u8, 1..5000_usize), 1..20)) {
            let bytes = (0..600_000_u32).map(|n| n.to_le_bytes()[(n % 3) as usize]).collect::<Vec<_>>();
            let mut window = Window::new(Cursor::new(&bytes), 0, &GO).unwrap();
            let mut plain = Cursor::new(&bytes);
            for (to, how, count) in moves {
                let to = match how {
                    0 => SeekFrom::Start(to.unsigned_abs()),
                    1 => SeekFrom::Current(to / 1000),
                    _ => SeekFrom::End(-to),
                };
                let (own, other) = (window.seek(to), plain.seek(to));
                prop_assert_eq!(own.as_ref().ok(), other.as_ref().ok());
                let read = |from: &mut dyn Read| {
                    let mut out = Vec::new();
                    from.take(count as u64).read_to_end(&mut out).unwrap();
                    out
                };
                prop_assert_eq!(read(&mut window), read(&mut plain));
            }
        }
    }
}
