//! One page of a tree ([MS-PST] 2.2.2.7).

use super::{Format, Listed, MAX_LEVEL, Node, Tree, bare, crc, signature, u16_at, u32_at, wide_at};
use crate::error::Damage;

/// Where a block is, and how long its data (as stored).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlockPlace {
    pub(crate) offset: u64,
    pub(crate) size: u16,
}

/// Where the parts of a page are.
struct Layout {
    count: usize,
    trailer: usize,
    entry_size: usize,
    level: usize,
}

const fn layout(format: Format) -> Layout {
    match format {
        // cEnt, cEntMax, cbEnt and cLevel are one byte each.
        Format::Ansi => Layout {
            count: 496,
            trailer: 500,
            entry_size: 498,
            level: 499,
        },
        Format::Unicode => Layout {
            count: 488,
            trailer: 496,
            entry_size: 490,
            level: 491,
        },
        // Here the first two have two bytes.
        Format::Unicode4k => Layout {
            count: 4056,
            trailer: 4072,
            entry_size: 4060,
            level: 4061,
        },
    }
}

impl Tree {
    /// `ptypeBBT` and `ptypeNBT`.
    pub(super) const fn page_type(self) -> u8 {
        match self {
            Self::Blocks => 0x80,
            Self::Nodes => 0x81,
        }
    }

    /// The least bytes an entry of a leaf has.
    const fn leaf_entry(self, format: Format) -> usize {
        match (self, format) {
            (Self::Blocks, Format::Ansi) => 12,
            (Self::Blocks, _) => 24,
            (Self::Nodes, Format::Ansi) => 16,
            (Self::Nodes, _) => 32,
        }
    }
}

/// A page whose structure was checked.
#[derive(Debug)]
pub(crate) struct Page {
    tree: Tree,
    pub(super) level: u8,
    pub(super) bid: u64,
    keys: Vec<u64>,
    entry_size: usize,
    bytes: Vec<u8>,
}

impl Page {
    /// Reads a page of `tree` that stands at `offset`, and says whether its checksum is wrong.
    pub(super) fn read(
        bytes: Vec<u8>,
        offset: u64,
        tree: Tree,
        format: Format,
    ) -> Result<(Self, bool), Damage> {
        let at = layout(format);
        let wide = format.wide();
        let kind = tree.page_type();
        if bytes.len() != format.page_size()
            || bytes.get(at.trailer..at.trailer + 2) != Some(&[kind, kind])
        {
            return Err(Damage::Page);
        }
        let (bid, crc) = match format {
            Format::Ansi => (u32_at(&bytes, 504).map(u64::from), u32_at(&bytes, 508)),
            Format::Unicode | Format::Unicode4k => (
                wide_at(&bytes, at.trailer + 8, 8),
                u32_at(&bytes, at.trailer + 4),
            ),
        };
        let bid = bid.ok_or(Damage::Page)?;
        let count = if format == Format::Unicode4k {
            usize::from(u16_at(&bytes, at.count).ok_or(Damage::Page)?)
        } else {
            usize::from(bytes[at.count])
        };
        let entry_size = usize::from(bytes[at.entry_size]);
        let level = bytes[at.level];
        let least = if level == 0 {
            tree.leaf_entry(format)
        } else {
            3 * wide
        };
        if level >= MAX_LEVEL || entry_size < least || count * entry_size > at.count {
            return Err(Damage::Page);
        }
        let mut keys = Vec::with_capacity(count);
        for index in 0..count {
            let key = wide_at(&bytes, index * entry_size, wide).ok_or(Damage::Page)?;
            let key = match tree {
                Tree::Blocks => bare(key),
                // The upper half of a node's number can hold anything.
                Tree::Nodes => key & u64::from(u32::MAX),
            };
            if keys.last().is_some_and(|last| *last >= key) {
                return Err(Damage::Page);
            }
            keys.push(key);
        }
        let is_doubtful = crc != Some(crc::crc32(&bytes[..at.trailer]))
            || u16_at(&bytes, at.trailer + 2) != Some(signature(offset, bid));
        Ok((
            Self {
                tree,
                level,
                bid,
                keys,
                entry_size,
                bytes,
            },
            is_doubtful,
        ))
    }

    /// Whether it is a page of `tree`.
    pub(super) fn is_of(&self, tree: Tree) -> bool {
        self.tree == tree
    }

    /// The numbers its entries are sorted by.
    pub(super) fn keys(&self) -> &[u64] {
        &self.keys
    }

    fn field(&self, index: usize, field: usize, wide: usize) -> Option<u64> {
        wide_at(&self.bytes, index * self.entry_size + field * wide, wide)
    }

    /// The page an entry of an upper level leads to: its number and its place.
    pub(super) fn child(&self, index: usize, format: Format) -> Option<(u64, u64)> {
        let wide = format.wide();
        Some((self.field(index, 1, wide)?, self.field(index, 2, wide)?))
    }

    /// The block an entry of a leaf is about.
    pub(super) fn block(&self, index: usize, format: Format) -> Option<BlockPlace> {
        let wide = format.wide();
        Some(BlockPlace {
            offset: self.field(index, 1, wide)?,
            size: u16_at(&self.bytes, index * self.entry_size + 2 * wide)?,
        })
    }

    /// The node an entry of a leaf is about.
    pub(super) fn node(&self, index: usize, format: Format) -> Option<Listed> {
        let wide = format.wide();
        let start = index * self.entry_size;
        Some(Listed {
            nid: u32_at(&self.bytes, start)?,
            parent: u32_at(&self.bytes, start + 3 * wide)?,
            node: Node {
                data: self.field(index, 1, wide)?,
                sub: self.field(index, 2, wide)?,
            },
        })
    }
}
