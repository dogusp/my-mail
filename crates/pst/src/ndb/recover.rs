//! Finding the leaves of both trees without the trees: when a page is broken, the whole file is read once
//! for pages that say of themselves that they are leaves.
//!
//! Outlook writes a changed page to a new place, so older copies of the same leaf are found too. The number of a page
//! says which is newer: numbers of blocks and pages only rise (2.2.2.6: `bidNextP`). To keep a message that was deleted from coming back through an old copy, a node counts only
//! when the newest leaf around its number has it.

use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::sync::Arc;

use super::page::Page;
use super::tree::Found;
use super::{Format, Ndb, Tree};
use crate::error::{Damage, Fault, whole};

/// How much of the file is read at once: a multiple of both page sizes.
const CHUNK: usize = 1 << 20;
/// The most leaves remembered of each tree, 32 bytes each: enough for a file of 50 GB and all its old copies.
pub(super) const MAX_LEAVES: usize = 1 << 20;
/// How many leaves around one number are compared.
const MAX_STEPS: usize = 4096;
/// How many of those are read.
const MAX_CANDIDATES: usize = 32;

/// A leaf, by what stands in it.
#[derive(Debug, Clone, Copy)]
struct Leaf {
    first: u64,
    last: u64,
    bid: u64,
    offset: u64,
}

/// The leaves of one tree, sorted by their first number.
#[derive(Debug, Default)]
struct Leaves {
    leaves: Vec<Leaf>,
    /// The largest last number up to each leaf: where looking back can end.
    furthest: Vec<u64>,
}

impl Leaves {
    fn sort(&mut self) {
        self.leaves
            .sort_unstable_by_key(|leaf| (leaf.first, leaf.bid));
        let mut furthest = 0;
        self.furthest = self
            .leaves
            .iter()
            .map(|leaf| {
                furthest = leaf.last.max(furthest);
                furthest
            })
            .collect();
    }

    /// The leaves around `key`, the newest first.
    fn around(&self, key: u64) -> Vec<Leaf> {
        let end = self.leaves.partition_point(|leaf| leaf.first <= key);
        let mut found = (0..end)
            .rev()
            .take(MAX_STEPS)
            .take_while(|index| self.furthest[*index] >= key)
            .map(|index| self.leaves[index])
            .filter(|leaf| leaf.last >= key)
            .collect::<Vec<_>>();
        found.sort_unstable_by_key(|leaf| std::cmp::Reverse(leaf.bid));
        found.truncate(MAX_CANDIDATES);
        found
    }

    /// The first number after `key` at which a leaf begins.
    fn next_start(&self, key: u64) -> Option<u64> {
        let index = self.leaves.partition_point(|leaf| leaf.first <= key);
        self.leaves.get(index).map(|leaf| leaf.first)
    }
}

/// The leaves of both trees.
#[derive(Debug, Default)]
pub(super) struct Recovered {
    blocks: Leaves,
    nodes: Leaves,
}

impl Recovered {
    const fn of(&self, tree: Tree) -> &Leaves {
        match tree {
            Tree::Blocks => &self.blocks,
            Tree::Nodes => &self.nodes,
        }
    }
}

impl<R: Read + Seek> Ndb<R> {
    /// Reads the whole file for leaves, once.
    pub(super) fn search_file(&mut self) -> Result<(), Fault> {
        if self.recovered.is_some() {
            return Ok(());
        }
        tracing::warn!("a page of the file is broken: searching the file for its parts");
        let format = self.format();
        let size = format.page_size();
        let trailer = match format {
            Format::Ansi => 500,
            Format::Unicode => 496,
            Format::Unicode4k => 4072,
        };
        let mut found = Recovered::default();
        let mut chunk = vec![0; CHUNK];
        let mut offset = 0;
        self.reader.seek(SeekFrom::Start(0)).map_err(Fault::Io)?;
        while offset < self.len {
            let length = usize::try_from(self.len - offset).map_or(CHUNK, |left| left.min(CHUNK));
            self.reader
                .read_exact(&mut chunk[..length])
                .map_err(Fault::Io)?;
            for (index, bytes) in chunk[..length].chunks_exact(size).enumerate() {
                let tree = match bytes[trailer..trailer + 2] {
                    [0x80, 0x80] => Tree::Blocks,
                    [0x81, 0x81] => Tree::Nodes,
                    _ => continue,
                };
                let place = offset + (index * size) as u64;
                // Only leaves that are whole: there is no parent to compare them with.
                let Ok((page, false)) = Page::read(bytes.to_vec(), place, tree, format) else {
                    continue;
                };
                let ([first, .., last] | [first @ last]) = page.keys() else {
                    continue;
                };
                let leaves = match tree {
                    Tree::Blocks => &mut found.blocks.leaves,
                    Tree::Nodes => &mut found.nodes.leaves,
                };
                if page.level > 0 {
                    continue;
                }
                if leaves.len() >= self.most_leaves {
                    self.is_incomplete = true;
                } else {
                    leaves.push(Leaf {
                        first: *first,
                        last: *last,
                        bid: page.bid,
                        offset: place,
                    });
                }
            }
            offset += length as u64;
        }
        found.blocks.sort();
        found.nodes.sort();
        self.recovered = Some(found);
        Ok(())
    }

    /// The page of a leaf that was found; `None` when it is not there any more. That it cannot be read is an error.
    fn recovered_page(&mut self, tree: Tree, leaf: Leaf) -> Result<Option<Arc<Page>>, Fault> {
        let place = super::PageRef {
            bid: leaf.bid,
            offset: leaf.offset,
        };
        Ok(whole(self.page(tree, place, Some(0), &(0..u64::MAX)))?.ok())
    }

    /// The entries for `key`, the newest first.
    pub(super) fn recovered_all(&mut self, tree: Tree, key: u64) -> Result<Vec<Found>, Fault> {
        let around = self
            .recovered
            .as_ref()
            .map(|recovered| recovered.of(tree).around(key))
            .unwrap_or_default();
        let mut found = Vec::new();
        for leaf in around {
            if let Some(page) = self.recovered_page(tree, leaf)?
                && let Ok(index) = page.keys().binary_search(&key)
            {
                found.push((page, index));
            }
        }
        Ok(found)
    }

    /// The first entry in `range` that the newest leaf around it has.
    pub(super) fn recovered_next(
        &mut self,
        tree: Tree,
        range: Range<u64>,
    ) -> Result<Option<Found>, Fault> {
        let mut key = range.start;
        while key < range.end {
            // Its next number is in one of the leaves around it, or where the next leaf begins.
            let Some(leaves) = self.recovered.as_ref().map(|recovered| recovered.of(tree)) else {
                return Err(Damage::Page.into());
            };
            let mut next = leaves.next_start(key);
            let around = leaves.around(key);
            for (age, leaf) in around.into_iter().enumerate() {
                let Some(page) = self.recovered_page(tree, leaf)? else {
                    continue;
                };
                let index = page.keys().partition_point(|own| *own < key);
                match page.keys().get(index) {
                    Some(own) if *own == key && age == 0 => return Ok(Some((page, index))),
                    // An older leaf has it and the newest does not: it was deleted.
                    Some(own) if *own == key => {
                        let after = page.keys().get(index + 1).copied();
                        next = next.into_iter().chain(after).min();
                    }
                    Some(own) => next = next.into_iter().chain([*own]).min(),
                    None => {}
                }
            }
            match next {
                Some(next) => key = next,
                None => break,
            }
            self.charge(0)?;
        }
        Ok(None)
    }
}
