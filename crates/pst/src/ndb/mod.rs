//! The lowest layer of a .pst file ([MS-PST] 2.2): the header, the two trees of pages, and the blocks.
//!
//! It answers two questions: which blocks belong to a node ([`Ndb::node`]), and what is in a block
//! ([`Ndb::block`]). A place that is damaged is searched for once in the whole file ([`recover`]).

pub(crate) mod cache;
pub(crate) mod crc;
pub(crate) mod crypt;
pub(crate) mod header;
mod page;
mod recover;
mod tables;
mod tree;

#[cfg(test)]
mod samples;

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;

use self::cache::Cache;
use self::crypt::Crypt;
use self::header::{Header, PageRef};
use self::page::Page;
use self::recover::Recovered;
use crate::error::{Damage, Fault, whole};

/// How deep a tree of pages goes (2.2.2.7.7.1: `cLevel`), and how many data blocks of a tree stay in memory.
const MAX_LEVEL: u8 = 8;
const CACHED_PAGES: usize = 1024;
const CACHED_BLOCKS: usize = 64;
/// What looking at something costs, besides the bytes read: so that a small file that says the same place
/// again and again ends too.
const STEP: u64 = 64;

/// The three layouts of the format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    /// Outlook 97 to 2002: 32-bit places.
    Ansi,
    /// Outlook 2003 and later: 64-bit places.
    Unicode,
    /// Pages of 4096 bytes and compressed blocks: Outlook 2013's working copies.
    Unicode4k,
}

impl Format {
    pub(crate) const fn page_size(self) -> usize {
        match self {
            Self::Unicode4k => 4096,
            Self::Ansi | Self::Unicode => 512,
        }
    }

    /// Blocks begin at a multiple of it.
    const fn block_step(self) -> usize {
        match self {
            Self::Unicode4k => 512,
            Self::Ansi | Self::Unicode => 64,
        }
    }

    const fn block_trailer(self) -> usize {
        match self {
            Self::Ansi => 12,
            Self::Unicode => 16,
            Self::Unicode4k => 24,
        }
    }

    /// The largest block, with its trailer.
    const fn max_block(self) -> usize {
        match self {
            Self::Unicode4k => 65_536,
            Self::Ansi | Self::Unicode => 8192,
        }
    }

    /// The most data in one block.
    pub(crate) const fn max_data(self) -> usize {
        self.max_block() - self.block_trailer()
    }

    /// The size of a place or a number of a block.
    pub(crate) const fn wide(self) -> usize {
        match self {
            Self::Ansi => 4,
            Self::Unicode | Self::Unicode4k => 8,
        }
    }
}

/// Which of the two trees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tree {
    /// Where each block is.
    Blocks,
    /// Which blocks each node has.
    Nodes,
}

/// A node: its data, and the nodes in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Node {
    /// The block, or the tree of blocks, of its data; 0 for none.
    pub(crate) data: u64,
    /// The tree of the nodes in it; 0 for none.
    pub(crate) sub: u64,
}

/// A node with its number and the one it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) nid: u32,
    pub(crate) parent: u32,
    pub(crate) node: Node,
}

/// A block as it is read: decoded, unpacked.
#[derive(Debug, Clone)]
struct Block {
    data: Arc<[u8]>,
    is_doubtful: bool,
}

/// The little-endian numbers of the format; `None` past the end.
pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

pub(crate) fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

/// A place or number of a block, 4 or 8 bytes wide.
pub(crate) fn wide_at(bytes: &[u8], at: usize, wide: usize) -> Option<u64> {
    if wide == 4 {
        u32_at(bytes, at).map(u64::from)
    } else {
        u64_at(bytes, at)
    }
}

/// The two bytes that tie a page or block to its place (5.5).
fn signature(offset: u64, bid: u64) -> u16 {
    let mixed = offset ^ bid;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the two halves of the low 32 bits"
    )]
    let (high, low) = ((mixed >> 16) as u16, mixed as u16);
    high ^ low
}

/// The number of a block without the bit that readers have to ignore (2.2.2.2).
const fn bare(bid: u64) -> u64 {
    bid & !1
}

/// Whether a block holds places of others, not data. Those are never encoded.
const fn is_internal(bid: u64) -> bool {
    bid & 2 != 0
}

/// The file at its lowest layer.
#[derive(Debug)]
pub(crate) struct Ndb<R> {
    reader: R,
    len: u64,
    header: Header,
    crypt: Crypt,
    pages: Cache<u64, (Arc<Page>, bool)>,
    blocks: Cache<u64, Block>,
    /// The leaves of both trees, found by searching the whole file.
    recovered: Option<Recovered>,
    /// Whether a checksum was wrong in what was read since this was last cleared.
    pub(crate) is_doubtful: bool,
    /// Whether a page of a tree could not be read.
    pub(crate) is_broken: bool,
    /// Whether there is more in the file than is remembered or looked for: some of it may be missing.
    pub(crate) is_incomplete: bool,
    /// How many leaves of each tree are remembered when the file is searched.
    pub(crate) most_leaves: usize,
    /// How many bytes may still be looked at.
    pub(crate) budget: u64,
}

impl<R: Read + Seek> Ndb<R> {
    /// Reads the header.
    pub(crate) fn open(mut reader: R) -> Result<Self, crate::PstError> {
        let len = reader
            .seek(SeekFrom::End(0))
            .map_err(crate::PstError::Read)?;
        reader
            .seek(SeekFrom::Start(0))
            .map_err(crate::PstError::Read)?;
        let mut bytes = Vec::with_capacity(header::SIZE);
        (&mut reader)
            .take(header::SIZE as u64)
            .read_to_end(&mut bytes)
            .map_err(crate::PstError::Read)?;
        let header = Header::read(&bytes)?;
        Ok(Self {
            reader,
            len,
            crypt: header.crypt,
            is_doubtful: header.is_doubtful,
            header,
            pages: Cache::new(CACHED_PAGES),
            blocks: Cache::new(CACHED_BLOCKS),
            recovered: None,
            is_broken: false,
            is_incomplete: false,
            most_leaves: recover::MAX_LEAVES,
            budget: u64::MAX,
        })
    }

    pub(crate) const fn header(&self) -> &Header {
        &self.header
    }

    pub(crate) const fn format(&self) -> Format {
        self.header.format
    }

    /// The size of the file.
    pub(crate) const fn len(&self) -> u64 {
        self.len
    }

    /// Reads the header again: whether another program wrote the file since it was opened.
    pub(crate) fn has_changed(&mut self) -> Result<bool, io::Error> {
        let len = self.reader.seek(SeekFrom::End(0))?;
        self.reader.seek(SeekFrom::Start(0))?;
        let mut bytes = Vec::with_capacity(header::SIZE);
        (&mut self.reader)
            .take(header::SIZE as u64)
            .read_to_end(&mut bytes)?;
        Ok(len != self.len || Header::read(&bytes).ok().as_ref() != Some(&self.header))
    }

    /// Files whose header says "not encoded" while their blocks are (some export tools made them).
    pub(crate) fn assume_permuted(&mut self) {
        self.crypt = Crypt::Permute;
        self.blocks = Cache::new(CACHED_BLOCKS);
    }

    pub(crate) const fn crypt(&self) -> Crypt {
        self.crypt
    }

    /// Takes `bytes`, and the step to them, from what may be looked at.
    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), Fault> {
        let cost = STEP + bytes as u64;
        self.budget = self.budget.checked_sub(cost).ok_or(Fault::Spent)?;
        Ok(())
    }

    fn read_at(&mut self, offset: u64, size: usize) -> Result<Vec<u8>, Fault> {
        self.charge(size)?;
        let end = offset.checked_add(size as u64).ok_or(Damage::CutOff)?;
        if end > self.len {
            return Err(Damage::CutOff.into());
        }
        let mut bytes = vec![0; size];
        self.reader
            .seek(SeekFrom::Start(offset))
            .map_err(Fault::Io)?;
        match self.reader.read_exact(&mut bytes) {
            Ok(()) => Ok(bytes),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                Err(Damage::CutOff.into())
            }
            Err(error) => Err(Fault::Io(error)),
        }
    }

    const fn root(&self, tree: Tree) -> PageRef {
        match tree {
            Tree::Blocks => self.header.blocks,
            Tree::Nodes => self.header.nodes,
        }
    }

    /// The node with this number.
    pub(crate) fn node(&mut self, nid: u32) -> Result<Option<Listed>, Fault> {
        let format = self.format();
        Ok(self
            .find(Tree::Nodes, u64::from(nid))?
            .and_then(|(page, index)| page.node(index, format)))
    }

    /// The first node whose number is larger than `after`.
    pub(crate) fn next_node(&mut self, after: Option<u32>) -> Result<Option<Listed>, Fault> {
        let format = self.format();
        Ok(self
            .next_leaf(Tree::Nodes, after.map(u64::from))?
            .and_then(|(page, index)| page.node(index, format)))
    }

    /// The data of one block.
    pub(crate) fn block(&mut self, bid: u64) -> Result<Arc<[u8]>, Fault> {
        let bid = bare(bid);
        self.charge(0)?;
        if let Some(block) = self.blocks.get(&bid) {
            self.is_doubtful |= block.is_doubtful;
            return Ok(block.data);
        }
        let format = self.format();
        let place = self
            .find(Tree::Blocks, bid)?
            .and_then(|(page, index)| page.block(index, format))
            .ok_or(Damage::MissingBlock)?;
        let block = match self.read_block(bid, place) {
            Err(Fault::Damaged(damage)) => self.older_block(bid, place)?.ok_or(damage)?,
            other => other?,
        };
        self.is_doubtful |= block.is_doubtful;
        self.blocks.put(bid, block.clone());
        Ok(block.data)
    }

    /// Where the tree is damaged, another leaf that was found may know the right place.
    fn older_block(&mut self, bid: u64, wrong: page::BlockPlace) -> Result<Option<Block>, Fault> {
        let format = self.format();
        let places = self
            .recovered_all(Tree::Blocks, bid)?
            .into_iter()
            .filter_map(|(page, index)| page.block(index, format))
            .filter(|place| *place != wrong)
            .collect::<Vec<_>>();
        for place in places {
            if let Ok(block) = whole(self.read_block(bid, place))? {
                return Ok(Some(block));
            }
        }
        Ok(None)
    }

    fn read_block(&mut self, bid: u64, place: page::BlockPlace) -> Result<Block, Fault> {
        let format = self.format();
        let size = usize::from(place.size);
        if size == 0 || size > format.max_data() {
            return Err(Damage::Block.into());
        }
        let trailer = format.block_trailer();
        // The block is as long as its data and trailer need, in steps of 64 bytes (2.2.2.8.2).
        let stored = (size + trailer).next_multiple_of(format.block_step());
        let mut bytes = self.read_at(place.offset, stored)?;
        let end = bytes.split_off(stored - trailer);
        bytes.truncate(size);
        // The number and the checksum stand in another order in the old layout (2.2.2.8.1).
        let (own_bid, crc) = match format {
            Format::Ansi => (u32_at(&end, 4).map(u64::from), u32_at(&end, 8)),
            Format::Unicode | Format::Unicode4k => (u64_at(&end, 8), u32_at(&end, 4)),
        };
        // What a block says of itself decides whether it is the one that was asked for (2.2.2.8.1: `bid`).
        if own_bid.map(bare) != Some(bid) {
            return Err(Damage::Block.into());
        }
        let is_doubtful = crc != Some(crc::crc32(&bytes))
            || u16_at(&end, 0) != Some(place.size)
            || u16_at(&end, 2) != Some(signature(place.offset, own_bid.unwrap_or_default()));
        if format == Format::Unicode4k {
            let full = u16_at(&end, 18).unwrap_or_default();
            if full != 0 && full != place.size {
                let data = self.unpack(bid, bytes, usize::from(full))?;
                return Ok(Block {
                    data: data.into(),
                    is_doubtful,
                });
            }
        }
        if !is_internal(bid) {
            self.crypt.decode(&mut bytes, bid);
        }
        Ok(Block {
            data: bytes.into(),
            is_doubtful,
        })
    }

    /// Unpacks a block of the 4K layout. Its description does not say for certain whether a packed block can be
    /// encoded too, so the packed form is tried as it stands first.
    fn unpack(&mut self, bid: u64, bytes: Vec<u8>, full: usize) -> Result<Vec<u8>, Fault> {
        self.charge(full)?;
        if let Some(data) = inflate(&bytes, full) {
            return Ok(data);
        }
        let mut bytes = bytes;
        if !is_internal(bid) {
            self.crypt.decode(&mut bytes, bid);
        }
        inflate(&bytes, full).ok_or(Fault::Damaged(Damage::Block))
    }

    /// The data blocks of a node, in order, and what kept the list from being whole.
    pub(crate) fn leaves(&mut self, bid: u64) -> Result<(Vec<u64>, Option<Damage>), Fault> {
        let mut leaves = Vec::new();
        if bare(bid) == 0 {
            return Ok((leaves, None));
        }
        if !is_internal(bid) {
            return Ok((vec![bid], None));
        }
        match self.collect_leaves(bid, None, &mut leaves) {
            Ok(()) => Ok((leaves, None)),
            Err(Fault::Damaged(damage)) => Ok((leaves, Some(damage))),
            Err(error) => Err(error),
        }
    }

    fn collect_leaves(
        &mut self,
        bid: u64,
        level: Option<u8>,
        leaves: &mut Vec<u64>,
    ) -> Result<(), Fault> {
        let block = self.block(bid)?;
        let own = *block.get(1).ok_or(Damage::Block)?;
        // 1 is a list of blocks (XBLOCK), 2 a list of those (XXBLOCK), and there is no 3 (2.2.2.8.3.2.1 and .2). Their
        // `lcbTotal` is not used: what counts is the data that is there.
        if block.first() != Some(&1) || !matches!(own, 1 | 2) || level.is_some_and(|l| l != own) {
            return Err(Damage::Block.into());
        }
        let count = usize::from(u16_at(&block, 2).ok_or(Damage::Block)?);
        let wide = self.format().wide();
        self.charge(count * wide)?;
        // No file has more blocks than fit into it.
        let most = usize::try_from(self.len / 64).unwrap_or(usize::MAX);
        for index in 0..count {
            let child = wide_at(&block, 8 + index * wide, wide).ok_or(Damage::Block)?;
            if own == 2 {
                if !is_internal(child) {
                    return Err(Damage::Block.into());
                }
                self.collect_leaves(child, Some(1), leaves)?;
            } else if is_internal(child) || leaves.len() >= most {
                return Err(Damage::Block.into());
            } else {
                leaves.push(child);
            }
        }
        Ok(())
    }

    /// Gives the data of a node to `take`, block by block, and says how much it was and what kept it from being
    /// whole. An error of `take` ends it.
    pub(crate) fn stream(
        &mut self,
        bid: u64,
        most: u64,
        take: &mut dyn FnMut(&[u8]) -> Result<(), Fault>,
    ) -> Result<(u64, Option<Damage>), Fault> {
        let (leaves, mut damage) = self.leaves(bid)?;
        let mut length = 0;
        for leaf in leaves {
            let data = match self.block(leaf) {
                Ok(data) => data,
                Err(Fault::Damaged(found)) => {
                    damage = Some(found);
                    break;
                }
                Err(error) => return Err(error),
            };
            if length + data.len() as u64 > most {
                damage = Some(Damage::Limit);
                break;
            }
            self.charge(data.len())?;
            length += data.len() as u64;
            take(&data)?;
        }
        Ok((length, damage))
    }

    /// The data of a node in memory, at most `most` bytes, and what is missing from it.
    pub(crate) fn data(
        &mut self,
        bid: u64,
        most: usize,
    ) -> Result<(Vec<u8>, Option<Damage>), Fault> {
        let mut all = Vec::new();
        let (_, damage) = self.stream(bid, most as u64, &mut |bytes| {
            all.extend_from_slice(bytes);
            Ok(())
        })?;
        Ok((all, damage))
    }

    /// The node with number `nid` in the tree `sub` (2.2.2.8.3.3).
    pub(crate) fn sub_node(&mut self, sub: u64, nid: u32) -> Result<Option<Node>, Fault> {
        let mut found = None;
        self.visit_sub_nodes(sub, Some(nid), &mut |own, node| {
            if own == nid {
                found = Some(node);
            }
        })?;
        Ok(found)
    }

    /// The nodes in `sub` whose number is of the type `kind`, at most `most`.
    pub(crate) fn sub_nodes(
        &mut self,
        sub: u64,
        kind: u32,
        most: usize,
    ) -> Result<Vec<(u32, Node)>, Fault> {
        let mut found = Vec::new();
        self.visit_sub_nodes(sub, None, &mut |nid, node| {
            if nid & 0x1f == kind && found.len() < most {
                found.push((nid, node));
            }
        })?;
        Ok(found)
    }

    /// Visits the nodes in `sub`: all, or the part of the tree where `wanted` would be.
    fn visit_sub_nodes(
        &mut self,
        sub: u64,
        wanted: Option<u32>,
        visit: &mut dyn FnMut(u32, Node),
    ) -> Result<(), Fault> {
        if bare(sub) == 0 {
            return Ok(());
        }
        let block = self.block(sub)?;
        let wide = self.format().wide();
        let level = *block.get(1).ok_or(Damage::Block)?;
        // `btype` 2, `cLevel` 0 for a leaf (SLBLOCK) and 1 above it (SIBLOCK): 2.2.2.8.3.3.
        if !is_internal(sub) || block.first() != Some(&2) || level > 1 {
            return Err(Damage::Block.into());
        }
        let count = usize::from(u16_at(&block, 2).ok_or(Damage::Block)?);
        self.charge(block.len())?;
        let start = if wide == 4 { 4 } else { 8 };
        // The upper half of a wide number can hold anything.
        let entry = |index: usize, fields: usize, field: usize| {
            wide_at(&block, start + (index * fields + field) * wide, wide).ok_or(Damage::Block)
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the number is its lower half"
        )]
        let nid = |value: u64| value as u32;
        if level == 0 {
            for index in 0..count {
                visit(
                    nid(entry(index, 3, 0)?),
                    Node {
                        data: entry(index, 3, 1)?,
                        sub: entry(index, 3, 2)?,
                    },
                );
            }
            return Ok(());
        }
        let mut children = Vec::with_capacity(count.min(block.len()));
        for index in 0..count {
            children.push((nid(entry(index, 2, 0)?), entry(index, 2, 1)?));
        }
        if let Some(wanted) = wanted {
            let child = children.iter().rfind(|(first, _)| *first <= wanted);
            children = child.copied().into_iter().collect();
        }
        for (_, child) in children {
            // One level only: what is below has to be a leaf.
            let leaf = self.block(child)?;
            if leaf.get(1) != Some(&0) {
                return Err(Damage::Block.into());
            }
            self.visit_sub_nodes(child, wanted, visit)?;
        }
        Ok(())
    }
}

/// Unpacks deflate (RFC 1951), also inside zlib's envelope (RFC 1950), to exactly `full` bytes.
fn inflate(bytes: &[u8], full: usize) -> Option<Vec<u8>> {
    use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};
    let is_zlib =
        u16_at(bytes, 0).is_some_and(|start| start & 0xf == 8 && start.swap_bytes() % 31 == 0);
    let zlib = is_zlib.then(|| decompress_to_vec_zlib_with_limit(bytes, full).ok());
    zlib.flatten()
        .or_else(|| decompress_to_vec_with_limit(bytes, full).ok())
        .filter(|data| data.len() == full)
}
