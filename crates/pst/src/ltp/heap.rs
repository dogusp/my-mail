//! The heap on a node ([MS-PST] 2.3.1): pieces of up to 3580 bytes, by block and number.

use std::io::{Read, Seek};
use std::ops::{Deref, Range};
use std::sync::Arc;

use crate::error::{Damage, Fault};
use crate::ndb::{Format, Ndb, u16_at, u32_at};

/// What begins a heap (`bSig`).
const HEAP: u8 = 0xec;

/// What is built on a heap (`bClientSig`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Client {
    Props,
    Table,
}

/// An open heap.
#[derive(Debug, Clone)]
pub(super) struct Heap {
    blocks: Vec<u64>,
    /// The piece everything else begins with.
    pub(super) root: u32,
}

/// A piece of a heap.
#[derive(Debug, Clone)]
pub(super) struct Item {
    block: Arc<[u8]>,
    range: Range<usize>,
}

impl Deref for Item {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // The range was checked when it was made.
        self.block.get(self.range.clone()).unwrap_or_default()
    }
}

impl Heap {
    /// Opens the heap in the data `bid`.
    pub(super) fn open<R: Read + Seek>(
        ndb: &mut Ndb<R>,
        bid: u64,
        client: Client,
    ) -> Result<Self, Fault> {
        let (blocks, damage) = ndb.leaves(bid)?;
        let Some(first) = blocks.first() else {
            return Err(damage.unwrap_or(Damage::Heap).into());
        };
        let start = ndb.block(*first)?;
        let expected = match client {
            Client::Props => 0xbc,
            Client::Table => 0x7c,
        };
        // `bSig` and `bClientSig` (2.3.1.2).
        if start.get(2..4) != Some(&[HEAP, expected]) {
            return Err(Damage::Heap.into());
        }
        let root = u32_at(&start, 4).ok_or(Damage::Heap)?;
        Ok(Self { blocks, root })
    }

    /// The piece `hid` names.
    pub(super) fn item<R: Read + Seek>(&self, ndb: &mut Ndb<R>, hid: u32) -> Result<Item, Fault> {
        // `hidIndex` and `hidBlockIndex` (2.3.1.1).
        let (index, block) = match ndb.format() {
            Format::Unicode4k => (hid >> 5 & 0x3fff, hid >> 19),
            Format::Ansi | Format::Unicode => (hid >> 5 & 0x7ff, hid >> 16),
        };
        let bid = self.blocks.get(block as usize).ok_or(Damage::Heap)?;
        let block = ndb.block(*bid)?;
        let range = piece(&block, index as usize).ok_or(Damage::Heap)?;
        ndb.charge(0)?;
        Ok(Item { block, range })
    }
}

/// Where the piece with this number is (`HNPAGEMAP`, 2.3.1.5). They count from 1 (2.3.1.1), and the pieces end where
/// their map begins.
fn piece(block: &[u8], index: usize) -> Option<Range<usize>> {
    let map = usize::from(u16_at(block, 0)?);
    let count = usize::from(u16_at(block, map)?);
    if index == 0 || index > count {
        return None;
    }
    let start = usize::from(u16_at(block, map + 4 + (index - 1) * 2)?);
    let end = usize::from(u16_at(block, map + 4 + index * 2)?);
    (start <= end && end <= map).then_some(start..end)
}

/// Whether a block begins like a heap.
pub(crate) fn is_heap(block: &[u8]) -> bool {
    block.get(2) == Some(&HEAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_is_inside_its_block() {
        // A map at 8 with two pieces, 4..6 and 6..8.
        let mut block = vec![8, 0, 0xec, 0xbc, 1, 2, 3, 4, 2, 0, 0, 0, 4, 0, 6, 0, 8, 0];
        assert_eq!(piece(&block, 1), Some(4..6));
        assert_eq!(piece(&block, 2), Some(6..8));
        assert_eq!(piece(&block, 0), None);
        assert_eq!(piece(&block, 3), None);
        // One that ends within the map, one that ends before it begins.
        block[16] = 9;
        assert_eq!(piece(&block, 2), None);
        block[16] = 5;
        assert_eq!(piece(&block, 2), None);
        // A map that is not there, or not whole.
        assert_eq!(piece(&block[..15], 2), None);
        assert_eq!(piece(&block[..9], 1), None);
        assert_eq!(piece(&[], 1), None);
    }
}
