//! Going down the two trees ([MS-PST] 2.2.2.7.7).
//!
//! Every page has to hold what its parent says: one level less (2.2.2.7.7.1: `cLevel`), and only numbers between its
//! own entry and the next (2.2.2.7.7.2: `btkey`). So no page can stand in two places, and a circle is not possible.

use std::io::{Read, Seek};
use std::ops::Range;
use std::sync::Arc;

use super::header::PageRef;
use super::page::Page;
use super::{Ndb, Tree, bare};
use crate::error::{Damage, Fault};

/// A leaf, and the entry in it.
pub(super) type Found = (Arc<Page>, usize);

impl<R: Read + Seek> Ndb<R> {
    /// The page at `place`, which has to be of `level` (when that is known) and hold numbers of `range` only.
    pub(super) fn page(
        &mut self,
        tree: Tree,
        place: PageRef,
        level: Option<u8>,
        range: &Range<u64>,
    ) -> Result<Arc<Page>, Fault> {
        self.charge(0)?;
        let (page, is_doubtful) = if let Some(known) = self.pages.get(&place.offset) {
            known
        } else {
            let bytes = self.read_at(place.offset, self.format().page_size())?;
            let (page, is_doubtful) = Page::read(bytes, place.offset, tree, self.format())?;
            let read = (Arc::new(page), is_doubtful);
            self.pages.put(place.offset, read.clone());
            read
        };
        let is_empty = page.keys().is_empty();
        let is_possible = bare(page.bid) == bare(place.bid)
            // A page of the other tree can be known from before.
            && page.is_of(tree)
            && level.is_none_or(|level| level == page.level && !is_empty)
            && page.keys().iter().all(|key| range.contains(key));
        if !is_possible {
            return Err(Damage::Page.into());
        }
        self.is_doubtful |= is_doubtful;
        Ok(page)
    }

    /// The entry for `key`.
    pub(super) fn find(&mut self, tree: Tree, key: u64) -> Result<Option<Found>, Fault> {
        match self.find_in_tree(tree, key) {
            Err(Fault::Damaged(_)) => {
                self.is_broken = true;
                self.search_file()?;
                Ok(self.recovered_all(tree, key)?.into_iter().next())
            }
            other => other,
        }
    }

    fn find_in_tree(&mut self, tree: Tree, key: u64) -> Result<Option<Found>, Fault> {
        let mut place = self.root(tree);
        let mut level = None;
        let mut range = 0..u64::MAX;
        loop {
            let page = self.page(tree, place, level, &range)?;
            if page.level == 0 {
                return Ok(page
                    .keys()
                    .binary_search(&key)
                    .ok()
                    .map(|index| (page, index)));
            }
            let after = page.keys().partition_point(|own| *own <= key);
            let Some(index) = after.checked_sub(1) else {
                return Ok(None);
            };
            (place, range) = self.child(&page, index, &range)?;
            level = Some(page.level - 1);
        }
    }

    /// Where the child of an entry is, and which numbers can be in it.
    fn child(
        &self,
        page: &Page,
        index: usize,
        range: &Range<u64>,
    ) -> Result<(PageRef, Range<u64>), Fault> {
        let (bid, offset) = page.child(index, self.format()).ok_or(Damage::Page)?;
        let start = page.keys()[index];
        let end = page.keys().get(index + 1).copied().unwrap_or(range.end);
        Ok((PageRef { bid, offset }, start..end))
    }

    /// The first entry whose key is larger than `after`.
    pub(super) fn next_leaf(
        &mut self,
        tree: Tree,
        after: Option<u64>,
    ) -> Result<Option<Found>, Fault> {
        let first = after.map_or(0, |after| after.saturating_add(1));
        self.next_in(tree, self.root(tree), None, first, &(0..u64::MAX))
    }

    /// The first entry of the page at `place`, or below it, that is not before `first`.
    fn next_in(
        &mut self,
        tree: Tree,
        place: PageRef,
        level: Option<u8>,
        first: u64,
        range: &Range<u64>,
    ) -> Result<Option<Found>, Fault> {
        let page = match self.page(tree, place, level, range) {
            Ok(page) => page,
            Err(Fault::Damaged(_)) => {
                self.is_broken = true;
                self.search_file()?;
                return self.recovered_next(tree, first.max(range.start)..range.end);
            }
            Err(error) => return Err(error),
        };
        if page.level == 0 {
            let index = page.keys().partition_point(|own| *own < first);
            return Ok((index < page.keys().len()).then_some((page, index)));
        }
        let start = page.keys().partition_point(|own| *own <= first);
        for index in start.saturating_sub(1)..page.keys().len() {
            let (child, inside) = self.child(&page, index, range)?;
            let found = self.next_in(tree, child, Some(page.level - 1), first, &inside)?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }
}
