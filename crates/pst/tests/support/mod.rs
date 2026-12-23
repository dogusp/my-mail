//! What the tests of whole files share.

#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::missing_panics_doc
)]

use std::cell::Cell;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::rc::Rc;

use my_mail_mime::Mime;
use my_mail_pst::{
    Entry, FolderId, MessageError, MessageId, Options, Pst, PstError, Step, Written,
};

use crate::maker::{Message, Props, Val, props, text, ticks};

pub type Open = Pst<Cursor<Vec<u8>>>;

/// 3 March 2014, 10:12 UTC.
pub const DAY: i64 = 1_393_841_520_000;

pub fn open(bytes: Vec<u8>) -> Open {
    Pst::open(Cursor::new(bytes), Options::default()).unwrap()
}

/// Somebody a message goes to.
pub fn recipient(kind: i32, name: &str, address: &str) -> Props {
    props([
        (0x0c15, Val::I32(kind)),
        (0x3001, text(name)),
        (0x3002, text("SMTP")),
        (0x3003, text(address)),
    ])
}

/// A plain message that was read.
pub fn mail(subject: &str) -> Message {
    Message {
        props: props([
            (0x001a, text("IPM.Note")),
            (0x0037, text(subject)),
            (0x0039, ticks(DAY)),
            (0x0e06, ticks(DAY + 5000)),
            (0x0e07, Val::I32(1)),
            (0x0e08, Val::I32(1234)),
            (0x0042, text("Mara Weber")),
            (0x0064, text("SMTP")),
            (0x0065, text("mara@example.com")),
            (0x1000, text("Hello Alex,\r\nthe offer is attached.\r\n")),
        ]),
        recipients: vec![recipient(1, "Alex Novak", "alex@example.org")],
        ..Message::default()
    }
}

/// The message after another, however many calls it takes.
pub fn next<R: Read + Seek>(
    pst: &mut Pst<R>,
    folder: FolderId,
    mut after: Option<MessageId>,
) -> Result<Option<Entry>, PstError> {
    loop {
        match pst.next_message(folder, after)? {
            Step::Message(entry) => return Ok(Some(entry)),
            Step::Pause(place) => {
                assert!(after.is_none_or(|after| after < place));
                after = Some(place);
            }
            Step::End => return Ok(None),
        }
    }
}

/// All messages of a folder, one after the other.
pub fn all(pst: &mut Open, folder: FolderId) -> Vec<Entry> {
    let mut found = Vec::<Entry>::new();
    while let Some(entry) = next(pst, folder, found.last().map(|own| own.id)).unwrap() {
        found.push(entry);
    }
    found
}

pub fn written(pst: &mut Open, message: MessageId) -> (Written, Vec<u8>) {
    let mut out = Vec::new();
    let told = pst.write_message(message, &mut out).unwrap();
    assert_eq!(told.size, out.len() as u64);
    (told, out)
}

pub fn read(message: &[u8]) -> Mime {
    let mime = Mime::read(message.to_vec()).unwrap();
    assert!(
        !mime.parts().any(|part| part.is_damaged()),
        "{}",
        String::from_utf8_lossy(message)
    );
    mime
}

/// A disk that fails once.
struct Flaky {
    disk: Cursor<Vec<u8>>,
    left: Rc<Cell<Option<u32>>>,
}

impl Read for Flaky {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.left.get() {
            Some(0) => {
                self.left.set(None);
                return Err(io::Error::other("a loose cable"));
            }
            Some(left) => self.left.set(Some(left - 1)),
            None => {}
        }
        self.disk.read(buffer)
    }
}

impl Seek for Flaky {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.disk.seek(to)
    }
}

/// Reads all messages of a folder, again and again, while the disk fails once: at the first read, then at the second,
/// until there are no more. Each time it is told, and nothing is missing after another try.
pub fn fail_once_everywhere(bytes: &[u8], folder: FolderId, items: usize) {
    let mut errors = 0;
    for at in 0.. {
        let left = Rc::new(Cell::new(None));
        let disk = Flaky {
            disk: Cursor::new(bytes.to_vec()),
            left: left.clone(),
        };
        let mut pst = Pst::open(disk, Options::default()).unwrap();
        left.set(Some(at));
        let (mut after, mut told, mut count) = (None, 0, 0);
        loop {
            let entry = match next(&mut pst, folder, after) {
                Ok(Some(entry)) => entry,
                Ok(None) => break,
                Err(error) => {
                    assert!(matches!(error, PstError::Read(_)));
                    told += 1;
                    continue;
                }
            };
            after = Some(entry.id);
            count += 1;
            let write = |pst: &mut Pst<Flaky>| pst.write_message(entry.id, &mut io::sink());
            let written = match write(&mut pst) {
                Err(MessageError::Read(_)) => {
                    told += 1;
                    write(&mut pst)
                }
                other => other,
            };
            assert_eq!(written.unwrap().losses, [], "read {at}");
        }
        assert_eq!(count, items, "read {at}");
        // Whether it came to fail.
        let has_failed = left.get().is_none();
        assert_eq!(told, u32::from(has_failed), "read {at}");
        if !has_failed {
            break;
        }
        errors += 1;
    }
    assert!(errors > 20);
}
