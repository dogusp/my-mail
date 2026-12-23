//! The tree of records on a heap ([MS-PST] 2.3.2).
//!
//! As with the trees of pages, a record counts only when it stands between its parent's number and the next, so
//! no part of the tree can be used twice.

use std::io::{Read, Seek};
use std::ops::Range;

use super::heap::{Heap, Item};
use crate::error::{Damage, Fault};
use crate::ndb::{Ndb, u16_at, u32_at};

/// What begins the header of a tree (`bTypeBTH`).
const TREE: u8 = 0xb5;
/// Eight levels of 400 records each are more than a file can hold.
const MAX_LEVELS: u8 = 8;

/// A tree whose numbers have 2 or 4 bytes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Bth {
    key: usize,
    data: usize,
    levels: u8,
    root: u32,
}

/// The records of one leaf.
#[derive(Debug)]
pub(super) struct Leaf {
    item: Item,
    key: usize,
    size: usize,
}

impl Leaf {
    /// Its records: the number, and what belongs to it.
    pub(super) fn records(&self) -> impl Iterator<Item = (u32, &[u8])> {
        self.item
            .chunks_exact(self.size)
            .map(|record| (key_of(record, self.key), &record[self.key..]))
    }
}

/// The number a record begins with. The length was checked by [`Bth::records`].
fn key_of(record: &[u8], size: usize) -> u32 {
    if size == 2 {
        u16_at(record, 0).map(u32::from)
    } else {
        u32_at(record, 0)
    }
    .unwrap_or_default()
}

impl Bth {
    /// Opens the tree whose header is the piece `hid`, with numbers of `key` bytes and at least `data` bytes for
    /// each.
    pub(super) fn open<R: Read + Seek>(
        ndb: &mut Ndb<R>,
        heap: &Heap,
        hid: u32,
        key: usize,
        data: usize,
    ) -> Result<Self, Fault> {
        let header = heap.item(ndb, hid)?;
        let [kind, own_key, own_data, levels, root @ ..] = &*header else {
            return Err(Damage::Heap.into());
        };
        let own_data = usize::from(*own_data);
        // `cbEnt` is at most 32; how many levels there may be is not said (2.3.2.1), and 8 hold far more than 2^32 rows.
        if *kind != TREE
            || usize::from(*own_key) != key
            || !(data..=32).contains(&own_data)
            || *levels > MAX_LEVELS
        {
            return Err(Damage::Heap.into());
        }
        Ok(Self {
            key,
            data: own_data,
            levels: *levels,
            root: u32_at(root, 0).ok_or(Damage::Heap)?,
        })
    }

    /// The bytes that belong to each number.
    pub(super) const fn data_size(&self) -> usize {
        self.data
    }

    /// The piece `hid` as records of `size` bytes, whose numbers have to rise and be in `range`: an entry above them
    /// has the first number of its records (2.3.2.2), so the next one ends the range. An empty tree has no piece at all
    /// (2.3.2.1), so one without records is damage.
    fn records<R: Read + Seek>(
        &self,
        ndb: &mut Ndb<R>,
        heap: &Heap,
        hid: u32,
        size: usize,
        range: &Range<u64>,
    ) -> Result<Item, Fault> {
        let item = heap.item(ndb, hid)?;
        ndb.charge(item.len())?;
        let mut last = None;
        for record in item.chunks_exact(size) {
            let key = u64::from(key_of(record, self.key));
            if last.is_some_and(|last| last >= key) || !range.contains(&key) {
                return Err(Damage::Heap.into());
            }
            last = Some(key);
        }
        if last.is_none() {
            return Err(Damage::Heap.into());
        }
        Ok(item)
    }

    /// The first leaf that has a number of at least `first`.
    pub(super) fn leaf_from<R: Read + Seek>(
        &self,
        ndb: &mut Ndb<R>,
        heap: &Heap,
        first: u64,
    ) -> Result<Option<Leaf>, Fault> {
        if self.root == 0 {
            return Ok(None);
        }
        self.leaf_in(ndb, heap, self.root, self.levels, first, &(0..1 << 32))
    }

    fn leaf_in<R: Read + Seek>(
        &self,
        ndb: &mut Ndb<R>,
        heap: &Heap,
        hid: u32,
        level: u8,
        first: u64,
        range: &Range<u64>,
    ) -> Result<Option<Leaf>, Fault> {
        if level == 0 {
            let size = self.key + self.data;
            let item = self.records(ndb, heap, hid, size, range)?;
            let last = item.chunks_exact(size).next_back();
            let is_there = last.is_some_and(|last| u64::from(key_of(last, self.key)) >= first);
            return Ok(is_there.then_some(Leaf {
                item,
                key: self.key,
                size,
            }));
        }
        let size = self.key + 4;
        let item = self.records(ndb, heap, hid, size, range)?;
        let mut children = item.chunks_exact(size).peekable();
        while let Some(child) = children.next() {
            let start = u64::from(key_of(child, self.key));
            let end = children
                .peek()
                .map_or(range.end, |next| u64::from(key_of(next, self.key)));
            if end <= first {
                continue;
            }
            let below = u32_at(child, self.key).ok_or(Damage::Heap)?;
            let found = self.leaf_in(ndb, heap, below, level - 1, first, &(start..end))?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }
}
