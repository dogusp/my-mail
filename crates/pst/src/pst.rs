//! An open file: its header, its password, and the writing of one message or item.

use std::collections::HashMap;
use std::io::{self, Read, Seek, Write};
use std::sync::Arc;

use crate::compose::{self, Loss, Written, items};
use crate::error::{Damage, Fault, whole};
use crate::folders::{Known, NextRows};
use crate::ids::{MESSAGE, MessageId, STORE, kind};
use crate::ltp::{Props, Table, is_heap};
use crate::ndb::cache::Cache;
use crate::ndb::crc::crc32;
use crate::ndb::crypt::Crypt;
use crate::ndb::{Format, Listed, Ndb, Node};
use crate::text::decode;
use crate::{ItemKind, MessageError, Output, Patch, PstError};

/// `PidTagPstPassword`.
const PASSWORD: u16 = 0x67ff;
/// What may always be looked at, however small the file is.
const SMALL: u64 = 256 * 1024 * 1024;
/// How many times its size a packed block of folders and lists holds, at most in a real file.
const PACKED: u64 = 16;
/// How many tables stay open.
const OPEN_TABLES: usize = 16;

/// What one message can become when the file is much smaller, and what all of them together can be more than the
/// file.
const SMALL_MESSAGE: u64 = 64 * 1024 * 1024;

/// The most bytes of an appointment or a contact, whatever a message may have: no more of it is read by `crates/ical`, and whoever reads it
/// has all of it in memory.
pub const MAX_ITEM_BYTES: u64 = my_mail_ical::MAX_BYTES as u64;
const SMALL_TOTAL: u64 = 1024 * 1024 * 1024;

/// How much may come out of a file.
///
/// Without packed blocks (all but the layout with 4K pages) a message is also never let grow beyond 4 times the
/// size of the file and 64 MB, and all together not beyond 8 times and 1 GB: base64, line ends and header fields
/// make less than half more of what is there, so only a file whose messages share their data gets that far. Packed
/// blocks can hold a thousand times their size, and then only these limits count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes of one message: [`MessageError::TooLarge`]. What an account takes is a good value.
    pub message: u64,
    /// The most bytes of all messages written from this [`Pst`], those included that failed or were written twice:
    /// [`MessageError::TotalReached`]. When the messages are stored here, this has to be what the disk has room
    /// for; a file of 300 KB can ask for terabytes otherwise.
    pub total: u64,
}

impl Default for Limits {
    /// 4 GiB for a message, and no other limit in all than that of the file's size.
    fn default() -> Self {
        Self {
            message: 4 * 1024 * 1024 * 1024,
            total: u64::MAX,
        }
    }
}

/// What the caller knows better than the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// The Windows code page of texts that do not say theirs, such as 1254 for Turkish: old files are full of
    /// them. Without it they are guessed.
    pub code_page: Option<u32>,
    /// How much may come out.
    pub limits: Limits,
}

/// What is known of a file as soon as it is open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct About {
    /// It is Outlook's working copy of an account (.ost). What is in it is on the server too.
    pub is_working_copy: bool,
    /// It has a password. That keeps nothing secret, but the format's description asks every program to ask for
    /// it: [`Pst::unlock`].
    pub has_password: bool,
    /// Its end is missing.
    pub is_cut_off: bool,
}

/// An open Outlook data file.
pub struct Pst<R> {
    pub(crate) ndb: Ndb<R>,
    pub(crate) options: Options,
    about: About,
    /// The checksum of the password that was not given yet.
    lock: Option<u32>,
    /// The folders, when they were read.
    pub(crate) known: Option<HashMap<u32, Known>>,
    pub(crate) tables: Cache<u32, Arc<Table>>,
    /// The rows that follow in the table a caller is going through.
    pub(crate) next_rows: NextRows,
    /// Whether those are all.
    pub(crate) is_complete: bool,
    /// How many bytes of messages were written.
    written: u64,
    /// What is the same for all appointments and contacts, once one was written.
    items: Option<Arc<items::Known>>,
}

/// What became of an appointment or a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct WrittenItem {
    /// Which of the two it is.
    pub kind: ItemKind,
    /// How many bytes were written.
    pub size: u64,
    /// What is missing.
    pub losses: Vec<Loss>,
}

impl<R> std::fmt::Debug for Pst<R> {
    /// Without what is in it.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Pst")
            .field("about", &self.about)
            .field("is_locked", &self.lock.is_some())
            .finish_non_exhaustive()
    }
}

impl<R: Read + Seek> Pst<R> {
    /// Opens a file. Only its first bytes and what it says of itself are read.
    ///
    /// # Errors
    /// When it is no such file, one that nobody but its organisation can read, or it cannot be read at all. A
    /// damaged file is opened.
    pub fn open(reader: R, options: Options) -> Result<Self, PstError> {
        Self::of(Ndb::open(reader)?, options)
    }

    /// Opens what is in the pages and blocks.
    fn of(mut ndb: Ndb<R>, options: Options) -> Result<Self, PstError> {
        ndb.budget = SMALL;
        let store = whole(ndb.node(STORE)).map_err(read_error)?;
        let mut lock = None;
        if let Ok(Some(store)) = store {
            Self::check_encoding(&mut ndb, store.node).map_err(read_error)?;
            let password =
                Props::open(&mut ndb, store.node).and_then(|props| props.get(&mut ndb, PASSWORD));
            lock = whole(password)
                .map_err(read_error)?
                .ok()
                .flatten()
                .and_then(|value| value.number())
                // The number has 32 bits, with or without a sign.
                .and_then(|value| u32::try_from(value & 0xffff_ffff).ok())
                .filter(|value| *value != 0);
        }
        let header = ndb.header();
        let about = About {
            is_working_copy: header.is_working_copy,
            has_password: lock.is_some(),
            is_cut_off: ndb.len() < header.size,
        };
        Ok(Self {
            ndb,
            options,
            about,
            lock,
            known: None,
            is_complete: true,
            tables: Cache::new(OPEN_TABLES),
            next_rows: NextRows::default(),
            written: 0,
            items: None,
        })
    }

    /// Some tools write files whose blocks are encoded though the header denies it.
    fn check_encoding(ndb: &mut Ndb<R>, store: Node) -> Result<(), Fault> {
        if ndb.crypt() != Crypt::None {
            return Ok(());
        }
        let first = |ndb: &mut Ndb<R>| {
            let leaves = whole(ndb.leaves(store.data))?;
            let Some(first) = leaves.ok().and_then(|(leaves, _)| leaves.first().copied()) else {
                return Ok(None);
            };
            Ok::<_, Fault>(whole(ndb.block(first))?.ok())
        };
        let Some(block) = first(ndb)? else {
            return Ok(());
        };
        if !is_heap(&block) {
            let mut decoded = block.to_vec();
            Crypt::Permute.decode(&mut decoded, 0);
            if is_heap(&decoded) {
                ndb.assume_permuted();
            }
        }
        Ok(())
    }

    /// What is known of the file.
    #[must_use]
    pub const fn about(&self) -> About {
        self.about
    }

    /// Tries a password, and says whether it is the right one. A file without one takes any.
    pub fn unlock(&mut self, password: &str) -> bool {
        if let Some(lock) = self.lock
            && !spellings(password, self.options.code_page)
                .iter()
                .any(|bytes| crc32(bytes) == lock)
        {
            return false;
        }
        self.lock = None;
        true
    }

    pub(crate) const fn is_locked(&self) -> bool {
        self.lock.is_some()
    }

    /// Allows as much work as a file of this size can be worth.
    pub(crate) fn allow_work(&mut self, times: u64) {
        let packed = if self.is_packed() { PACKED } else { 1 };
        let size = self.ndb.len().saturating_mul(packed);
        self.ndb.budget = size.saturating_mul(times).saturating_add(SMALL);
    }

    fn is_packed(&self) -> bool {
        self.ndb.format() == Format::Unicode4k
    }

    /// How many bytes may still be written in all.
    #[must_use]
    pub fn left_in_all(&self) -> u64 {
        let most = if self.is_packed() {
            u64::MAX
        } else {
            self.ndb.len().saturating_mul(8).saturating_add(SMALL_TOTAL)
        };
        most.min(self.options.limits.total)
            .saturating_sub(self.written)
    }

    /// Whether another program has written to the file since it was opened, so what was read of it may not fit
    /// together. Outlook does that while it has the file open.
    ///
    /// # Errors
    /// When it cannot be read.
    pub fn has_changed(&mut self) -> Result<bool, PstError> {
        self.ndb.has_changed().map_err(PstError::Read)
    }

    /// Writes a message as it travels (RFC 5322, MIME), and says what became of it.
    ///
    /// The files are read once, while they are written; a number that is made from them is put into the header at the
    /// end, see [`Output`].
    ///
    /// The same message of the same file always gives the same bytes. The memory this takes does not depend on
    /// the size of attached files. Output and work are limited, see [`Limits`]; for the time there is no clock here,
    /// but work is bounded by the size of the file. To stop it earlier, let the reader or `out` fail.
    ///
    /// # Errors
    /// When nothing of the message can be read, it is no mail, or reading or writing fails. What was written by
    /// then is no whole message.
    pub fn write_message(
        &mut self,
        message: MessageId,
        out: &mut dyn Output,
    ) -> Result<Written, MessageError> {
        let most = self.options.limits.message;
        let written = self.write(message, most, out, |this, node, out| {
            compose::write(&mut this.ndb, this.options, node.node, out)
        })?;
        let ((written, number), size) = written;
        if let Some(number) = number {
            let patch = Patch {
                at: number.at,
                size,
                bytes: number.text.as_bytes(),
            };
            out.patch(patch).map_err(MessageError::Output)?;
        }
        Ok(Written { size, ..written })
    }

    /// Writes an appointment as iCalendar (RFC 5545), or a contact or a list of contacts as vCard 3.0 (RFC 2426), and says
    /// what became of it.
    ///
    /// The same item of the same file always gives the same bytes. An appointment keeps the name it has everywhere, so two
    /// copies of it in one file have one name; a contact has none, and gets one that is made from its place in this file. A
    /// list names its members by those.
    ///
    /// Zones are named as IANA names them, without a description, where Outlook's name for them is known. A rule that ends
    /// says the last day it holds on. All of it is put together in memory; files of more than 20 MB in all are left out,
    /// and said to be. Tasks, notes and entries of a journal cannot be written.
    ///
    /// # Errors
    /// As [`write_message`](Self::write_message), and [`MessageError::NoItem`]. One of more than [`MAX_ITEM_BYTES`] is
    /// [`MessageError::TooLarge`] too.
    pub fn write_item(
        &mut self,
        item: MessageId,
        out: &mut dyn Output,
    ) -> Result<WrittenItem, MessageError> {
        let most = self.options.limits.message.min(MAX_ITEM_BYTES);
        let (written, size) = self.write(item, most, out, |this, node, out| {
            let known = match &this.items {
                Some(known) => Arc::clone(known),
                None => Arc::new(items::Known::read(&mut this.ndb)?),
            };
            let known = this.items.insert(known);
            let options = this.options;
            let written = items::read(&mut this.ndb, options, known, node.nid, node.node)?;
            out.write_all(written.text.as_bytes())
                .map_err(MessageError::Output)?;
            Ok(written)
        })?;
        Ok(WrittenItem {
            kind: written.kind,
            size,
            losses: written.losses,
        })
    }

    /// Lets `write` write what is in a node, `most` bytes and no more than there may be in all, and counts it.
    fn write<T>(
        &mut self,
        message: MessageId,
        mut most: u64,
        out: &mut dyn Output,
        write: impl FnOnce(&mut Self, Listed, &mut dyn Write) -> Result<T, MessageError>,
    ) -> Result<(T, u64), MessageError> {
        if self.is_locked() {
            return Err(MessageError::PasswordNeeded);
        }
        self.allow_work(12);
        if self.is_packed() {
            // Of a packed file the size of the file says little.
            let more = self.options.limits.message.saturating_mul(4);
            self.ndb.budget = self.ndb.budget.saturating_add(more);
        }
        self.ndb.is_doubtful = false;
        let node = self.ndb.node(message.0)?;
        let node = node
            .filter(|node| kind(node.nid) == MESSAGE)
            .ok_or(MessageError::Damaged(Damage::MissingNode))?;
        let total = self.left_in_all();
        if !self.is_packed() {
            let size = self.ndb.len().saturating_mul(4);
            most = most.min(size.saturating_add(SMALL_MESSAGE));
        }
        let mut out = Counter {
            out,
            count: 0,
            most: most.min(total),
            is_over: false,
        };
        let written = write(self, node, &mut out);
        self.written = self.written.saturating_add(out.count);
        match written {
            Ok(written) => Ok((written, out.count)),
            Err(_) if out.is_over && total <= most => Err(MessageError::TotalReached),
            Err(_) if out.is_over => Err(MessageError::TooLarge),
            Err(error) => Err(error),
        }
    }
}

/// Counts what goes through, and stops where it is too much.
struct Counter<'a> {
    out: &'a mut dyn Output,
    count: u64,
    most: u64,
    is_over: bool,
}

impl Write for Counter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.most - self.count {
            self.is_over = true;
            return Err(io::Error::other("a limit was reached"));
        }
        let count = self.out.write(bytes)?;
        self.count += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// What kept something from being read; damage was looked at before.
pub(crate) fn read_error(fault: Fault) -> PstError {
    PstError::Read(match fault {
        Fault::Spent => return PstError::TooMuchWork,
        Fault::Io(error) | Fault::Output(error) => error,
        Fault::Damaged(damage) => io::Error::other(damage),
    })
}

/// The bytes a password can have been: the description does not say in which charset, and Windows used the one
/// of its language.
fn spellings(password: &str, page: Option<u32>) -> Vec<Vec<u8>> {
    let mut found = vec![
        password.as_bytes().to_vec(),
        password.encode_utf16().flat_map(u16::to_le_bytes).collect(),
    ];
    if password.is_ascii() {
        return found;
    }
    for page in page.into_iter().chain(1250..=1258).chain([874]) {
        let letters = (0x80..=0xff_u8)
            .map(|byte| (decode(&[byte], Some(page)), byte))
            .collect::<HashMap<_, _>>();
        let bytes = password.chars().map(|letter| match u8::try_from(letter) {
            Ok(byte) if byte.is_ascii() => Some(byte),
            _ => letters
                .get(letter.encode_utf8(&mut [0; 4]) as &str)
                .copied(),
        });
        found.extend(bytes.collect::<Option<Vec<_>>>());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_in_every_charset() {
        assert_eq!(spellings("ab", None), [b"ab".to_vec(), b"a\0b\0".to_vec()]);
        let turkish = spellings("aşk", None);
        assert!(turkish.contains(&b"a\xfek".to_vec()));
        assert!(!turkish.contains(&b"a?k".to_vec()));
        assert!(spellings("Д", None).contains(&b"\xc4".to_vec()));
        assert!(spellings("ÿ", Some(850)).contains(&b"\x98".to_vec()));
    }

    #[test]
    fn leaves_that_are_not_remembered_make_contents_incomplete() {
        use crate::maker::{Coding, File, Folder, Layout, What};
        use crate::{FolderId, Step};
        let folders = (0..60).map(|index| Folder::new(0x500 + index, "a"));
        let mut file = File::new(Layout::Unicode, Coding::None).folders(folders);
        file.page_entries = 5;
        let mut made = file.make();
        let top = made
            .parts
            .iter()
            .rfind(|part| matches!(part.what, What::NodePage(1..)));
        let range = top.unwrap().range.clone();
        made.bytes[usize::try_from(range.start).unwrap()..usize::try_from(range.end).unwrap()]
            .fill(0);
        let read = |most: Option<usize>| {
            let mut ndb = Ndb::open(io::Cursor::new(made.bytes.clone())).unwrap();
            // The searching happens as soon as the file is open.
            ndb.most_leaves = most.unwrap_or(ndb.most_leaves);
            Pst::of(ndb, Options::default()).unwrap()
        };
        let mut pst = read(None);
        let contents = pst.contents().unwrap();
        assert!(contents.is_complete && contents.is_damaged);
        assert_eq!(contents.folders.len(), 60);
        let other = FolderId::from_number(0x700 << 5 | 2);
        assert_eq!(pst.next_message(other, None).unwrap(), Step::End);

        let mut pst = read(Some(40));
        let contents = pst.contents().unwrap();
        assert!(!contents.is_complete && contents.is_damaged);
        let told = pst.next_message(other, None);
        assert!(matches!(told, Err(PstError::TooMuchWork)));
    }
}
