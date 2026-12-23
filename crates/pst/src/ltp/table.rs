//! Tables ([MS-PST] 2.3.4): the folders in a folder, the messages in one, the recipients and the files of a
//! message. Rows are read one at a time, so the size of a table does not matter.

use std::io::{Read, Seek};

use super::bth::Bth;
use super::heap::{Client, Heap};
use super::props::{MAX_VALUE, Value, read_node};
use super::{Place, place_of};
use crate::error::{Damage, Fault};
use crate::ndb::{Ndb, Node, u16_at, u32_at};

/// The longest row: every column the format allows, with 8 bytes each and its bit.
const MAX_ROW: usize = 8 * 1024;

/// A column (`TCOLDESC`).
#[derive(Debug, Clone, Copy)]
struct Column {
    id: u16,
    kind: u16,
    offset: usize,
    size: usize,
    bit: usize,
}

/// Where the rows are.
#[derive(Debug)]
enum Rows {
    None,
    /// In a piece of the heap.
    Heap(u32),
    /// In blocks of their own, each with as many whole rows as fit.
    Blocks {
        blocks: Vec<u64>,
        in_each: usize,
    },
}

/// An open table.
#[derive(Debug)]
pub(crate) struct Table {
    heap: Heap,
    sub: u64,
    columns: Vec<Column>,
    /// The number of each row and where it is.
    index: Bth,
    rows: Rows,
    row_size: usize,
    /// Where the bits begin that say which cells of a row are there.
    bits: usize,
}

/// One row. Its cells are read when they are asked for.
#[derive(Debug)]
pub(crate) struct Row(Vec<u8>);

impl Table {
    /// Opens the table in `node`.
    pub(crate) fn open<R: Read + Seek>(ndb: &mut Ndb<R>, node: Node) -> Result<Self, Fault> {
        let heap = Heap::open(ndb, node.data, Client::Table)?;
        let info = heap.item(ndb, heap.root)?;
        let short = Damage::Heap;
        if info.first() != Some(&0x7c) {
            return Err(short.into());
        }
        let count = usize::from(*info.get(1).ok_or(short)?);
        let bits = usize::from(u16_at(&info, 6).ok_or(short)?);
        let row_size = usize::from(u16_at(&info, 8).ok_or(short)?);
        let index = u32_at(&info, 10).ok_or(short)?;
        let rows = u32_at(&info, 14).ok_or(short)?;
        if row_size == 0 || row_size > MAX_ROW || bits > row_size {
            return Err(short.into());
        }
        let mut columns = Vec::with_capacity(count);
        for index in 0..count {
            let at = 22 + index * 8;
            let column = Column {
                kind: u16_at(&info, at).ok_or(short)?,
                id: u16_at(&info, at + 2).ok_or(short)?,
                offset: usize::from(u16_at(&info, at + 4).ok_or(short)?),
                size: usize::from(*info.get(at + 6).ok_or(short)?),
                bit: usize::from(*info.get(at + 7).ok_or(short)?),
            };
            // One that stands outside its row is never there (2.3.4.4.1).
            if column.offset + column.size <= bits && bits + column.bit / 8 < row_size {
                columns.push(column);
            }
        }
        // The place of a row has two bytes in the old layout (2.3.4.3.1).
        let index = Bth::open(ndb, &heap, index, 4, 2)?;
        let rows = match place_of(rows) {
            None => Rows::None,
            Some(Place::Heap(hid)) => Rows::Heap(hid),
            Some(Place::Node(nid)) => {
                let node = ndb.sub_node(node.sub, nid)?.ok_or(Damage::MissingNode)?;
                // Rows whose blocks are not known are missed when they are asked for.
                let (blocks, _) = ndb.leaves(node.data)?;
                let first = match blocks.first() {
                    Some(first) => ndb.block(*first)?.len(),
                    None => 0,
                };
                // Each block but the last is full, and no row crosses into the next one (2.3.4.4).
                let full = if blocks.len() > 1 {
                    first
                } else {
                    ndb.format().max_data()
                };
                Rows::Blocks {
                    blocks,
                    in_each: full / row_size,
                }
            }
        };
        Ok(Self {
            heap,
            sub: node.sub,
            columns,
            index,
            rows,
            row_size,
            bits,
        })
    }

    /// The numbers of rows from `first` on, with where each is: those of one part of the index, or none at the end.
    pub(crate) fn row_ids<R: Read + Seek>(
        &self,
        ndb: &mut Ndb<R>,
        first: u64,
    ) -> Result<Vec<(u32, u32)>, Fault> {
        let Some(leaf) = self.index.leaf_from(ndb, &self.heap, first)? else {
            return Ok(Vec::new());
        };
        let is_wide = self.index.data_size() >= 4;
        Ok(leaf
            .records()
            .filter(|(id, _)| u64::from(*id) >= first)
            .filter_map(|(id, data)| {
                let row = if is_wide {
                    u32_at(data, 0)?
                } else {
                    u32::from(u16_at(data, 0)?)
                };
                Some((id, row))
            })
            .collect())
    }

    /// Whether there is a row with the number `id`.
    pub(crate) fn has_row<R: Read + Seek>(&self, ndb: &mut Ndb<R>, id: u32) -> Result<bool, Fault> {
        let rows = self.row_ids(ndb, u64::from(id))?;
        Ok(rows.first().is_some_and(|(own, _)| *own == id))
    }

    /// The row at `place`.
    pub(crate) fn row<R: Read + Seek>(&self, ndb: &mut Ndb<R>, place: u32) -> Result<Row, Fault> {
        let place = place as usize;
        let bytes = match &self.rows {
            Rows::None => None,
            Rows::Heap(hid) => cut(&self.heap.item(ndb, *hid)?, place, self.row_size),
            Rows::Blocks { blocks, in_each } => {
                let block = place.checked_div(*in_each).and_then(|at| blocks.get(at));
                match block {
                    Some(block) => cut(&ndb.block(*block)?, place % in_each, self.row_size),
                    None => None,
                }
            }
        };
        ndb.charge(self.row_size)?;
        bytes.map(Row).ok_or(Fault::Damaged(Damage::Heap))
    }

    /// The value in a column of `row`; `None` when it has none.
    pub(crate) fn cell<R: Read + Seek>(
        &self,
        ndb: &mut Ndb<R>,
        row: &Row,
        id: u16,
    ) -> Result<Option<Value>, Fault> {
        let Some(column) = self.columns.iter().find(|column| column.id == id) else {
            return Ok(None);
        };
        // Without its bit a cell holds anything at all (2.3.4.4.3).
        let bits = row.0.get(self.bits + column.bit / 8).copied();
        if bits.is_none_or(|bits| bits & (0x80 >> (column.bit % 8)) == 0) {
            return Ok(None);
        }
        let Some(cell) = row.0.get(column.offset..column.offset + column.size) else {
            return Ok(None);
        };
        let bytes = if Value::fixed_size(column.kind).is_some() {
            cell.to_vec()
        } else {
            match place_of(u32_at(cell, 0).ok_or(Damage::Heap)?) {
                None => Vec::new(),
                Some(Place::Heap(hid)) => {
                    let item = self.heap.item(ndb, hid)?;
                    ndb.charge(item.len())?;
                    item.to_vec()
                }
                Some(Place::Node(nid)) => read_node(ndb, self.sub, nid, MAX_VALUE)?,
            }
        };
        Ok(Value::read(column.kind, bytes))
    }
}

fn cut(bytes: &[u8], place: usize, size: usize) -> Option<Vec<u8>> {
    let start = place.checked_mul(size)?;
    Some(bytes.get(start..start.checked_add(size)?)?.to_vec())
}
