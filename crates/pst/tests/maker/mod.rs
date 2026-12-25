//! Writes small .pst files for the tests, after [MS-PST] and for the layout with 4K pages after libpff's
//! description. It shares nothing with the reader but the tables of the encodings, so that a mistake in one is not
//! repeated in the other.
//!
//! Everything in the files is made up. The unit tests, the benchmark and the fuzz targets use it too.

#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::missing_panics_doc,
    clippy::must_use_candidate
)]

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Seek, SeekFrom, Write};
use std::ops::Range;

// The unit tests have it a second time, as a part of the crate.
pub mod outlook;
#[allow(clippy::duplicate_mod)]
#[path = "../../src/ndb/tables.rs"]
mod tables;

/// Which of the three layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Ansi,
    Unicode,
    Pages4k,
}

/// How blocks are encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    None,
    Permute,
    Cyclic,
    /// Permuted, though the header says it is not.
    Hidden,
}

pub const LAYOUTS: [Layout; 3] = [Layout::Ansi, Layout::Unicode, Layout::Pages4k];
pub const CODINGS: [Coding; 4] = [
    Coding::None,
    Coding::Permute,
    Coding::Cyclic,
    Coding::Hidden,
];

/// The value of a property.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    I32(i32),
    I64(i64),
    Bool(bool),
    Time(u64),
    /// Text in UTF-16.
    Str(String),
    /// Text in a code page.
    Str8(Vec<u8>),
    Bin(Vec<u8>),
    ManyBin(Vec<Vec<u8>>),
    /// Several texts in UTF-16.
    ManyStr(Vec<String>),
    /// A node inside, and its size.
    Object(u32, u32),
    /// So many bytes that are made while the file is written.
    Fill(u64),
    /// A place in a node inside that is not there.
    Dangling(u16),
}

pub fn text(text: &str) -> Val {
    Val::Str(text.to_owned())
}

/// 100 ns since 1601, of milliseconds since 1970.
pub fn ticks(millis: i64) -> Val {
    Val::Time(u64::try_from(millis + 11_644_473_600_000).unwrap() * 10_000)
}

/// Properties by their number.
pub type Props = BTreeMap<u16, Val>;

pub fn props<const N: usize>(all: [(u16, Val); N]) -> Props {
    all.into_iter().collect()
}

/// A file or a message that is attached.
#[derive(Debug, Clone, Default)]
pub struct Attachment {
    pub props: Props,
    pub message: Option<Box<Message>>,
    /// Only the row in the table, no node.
    pub is_missing: bool,
}

/// A message.
#[derive(Debug, Clone, Default)]
pub struct Message {
    pub props: Props,
    pub recipients: Vec<Props>,
    pub attachments: Vec<Attachment>,
    /// The number its parent has in the tree of nodes, when it is not the folder.
    pub parent: Option<u32>,
    /// The folder's table does not name it.
    pub is_unlisted: bool,
    /// The table names it, but there is no such node.
    pub is_missing: bool,
}

/// A folder. Its number is given: `index << 5 | 2`.
#[derive(Debug, Clone, Default)]
pub struct Folder {
    pub nid: u32,
    pub props: Props,
    pub messages: Vec<Message>,
    pub folders: Vec<Folder>,
}

impl Folder {
    pub fn new(index: u32, name: &str) -> Self {
        Self {
            nid: index << 5 | 2,
            props: props([(0x3001, text(name)), (0x360a, Val::Bool(false))]),
            ..Self::default()
        }
    }

    pub fn class(mut self, class: &str) -> Self {
        self.props.insert(0x3613, text(class));
        self
    }

    pub fn messages(mut self, messages: impl IntoIterator<Item = Message>) -> Self {
        self.messages.extend(messages);
        self
    }

    pub fn folders(mut self, folders: impl IntoIterator<Item = Self>) -> Self {
        self.folders.extend(folders);
        self
    }
}

/// The number of the root folder, which is in itself.
pub const ROOT: u32 = 0x122;
/// The number of "Top of Personal Folders" in these files.
pub const TOP: u32 = 0x8022;

/// The id of a folder in the store.
pub fn entry_id(nid: u32) -> Val {
    let mut id = vec![0; 4];
    id.extend([7; 16]);
    id.extend(nid.to_le_bytes());
    Val::Bin(id)
}

/// A whole file.
#[derive(Debug, Clone)]
pub struct File {
    pub layout: Layout,
    pub coding: Coding,
    /// `SM`, or `SO` for a working copy.
    pub client: [u8; 2],
    pub version: Option<u16>,
    pub store: Props,
    /// The folders below the top.
    pub folders: Vec<Folder>,
    /// Folders beside the top.
    pub outside: Vec<Folder>,
    /// The streams of named properties: group, name, number.
    pub names: Vec<([u8; 16], String, u16)>,
    /// Named properties whose name is a number: group, name, number.
    pub numbers: Vec<([u8; 16], u32, u16)>,
    /// How many entries a page of a tree has at most, to make deep trees of few.
    pub page_entries: usize,
    /// The largest block of data, to make trees of blocks of little data.
    pub block_data: usize,
    /// Blocks of the layout with 4K pages are packed.
    pub is_packed: bool,
    /// Equal blocks are written once, which no real program does: a small file that says a lot.
    pub is_shared: bool,
    /// Nodes that get the data of another one: number, and whose.
    pub same: Vec<(u32, u32)>,
}

impl File {
    pub fn new(layout: Layout, coding: Coding) -> Self {
        Self {
            layout,
            coding,
            client: *b"SM",
            version: None,
            store: props([(0x3001, text("old mail")), (0x35e0, entry_id(TOP))]),
            folders: Vec::new(),
            outside: Vec::new(),
            names: Vec::new(),
            numbers: Vec::new(),
            page_entries: usize::MAX,
            block_data: usize::MAX,
            is_packed: false,
            is_shared: false,
            same: Vec::new(),
        }
    }

    pub fn folders(mut self, folders: impl IntoIterator<Item = Folder>) -> Self {
        self.folders.extend(folders);
        self
    }

    /// The file in memory.
    pub fn make(self) -> Made {
        let mut out = Cursor::new(Vec::new());
        let parts = self.write(&mut out);
        Made {
            bytes: out.into_inner(),
            parts,
        }
    }

    /// Writes the file, and says where everything is in it.
    pub fn write<W: Write + Seek>(self, out: W) -> Vec<Part> {
        let mut writer = Writer {
            out,
            at: if self.layout == Layout::Pages4k {
                0x24000
            } else {
                0x4600
            },
            layout: self.layout,
            coding: self.coding,
            page_entries: self.page_entries,
            block_data: self.block_data,
            is_packed: self.is_packed,
            is_shared: self.is_shared,
            seen: HashMap::new(),
            blocks: Vec::new(),
            nodes: Vec::new(),
            parts: Vec::new(),
            next_block: 4,
            next_page: 0x4000,
            next_message: 0x10000,
            owner: 0,
        };
        writer.owner = 0x21;
        let (data, sub) = writer.props(&self.store, Vec::new());
        writer.nodes.push((0x21, data, sub, 0));
        writer.names(&self.names, &self.numbers);
        let mut top = Folder::new(TOP >> 5, "Top of Personal Folders");
        top.folders = self.folders;
        let mut root = Folder::new(ROOT >> 5, "");
        root.folders = self.outside;
        root.folders.push(top);
        writer.folder(root, ROOT);
        for (nid, other) in self.same {
            let (_, data, sub, _) = *writer.nodes.iter().find(|node| node.0 == other).unwrap();
            let node = writer.nodes.iter_mut().find(|node| node.0 == nid).unwrap();
            (node.1, node.2) = (data, sub);
        }
        writer.finish(self.client, self.version)
    }
}

/// What a part of the file is, whose it is, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub what: What,
    /// The node it was written for; 0 for the trees.
    pub node: u32,
    pub range: Range<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Header,
    Data,
    /// A block with the places of others.
    List,
    /// A block with nodes.
    Nodes,
    /// A page of the tree of blocks: its level.
    BlockPage(u8),
    NodePage(u8),
}

/// A file in memory.
#[derive(Debug, Clone)]
pub struct Made {
    pub bytes: Vec<u8>,
    pub parts: Vec<Part>,
}

/// The checksum, byte by byte.
pub fn crc(bytes: &[u8]) -> u32 {
    static TABLE: std::sync::LazyLock<[u32; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|byte| {
            (0..8).fold(byte as u32, |crc, _| {
                if crc & 1 == 1 {
                    crc >> 1 ^ 0xedb8_8320
                } else {
                    crc >> 1
                }
            })
        })
    });
    bytes.iter().fold(0, |crc, byte| {
        crc >> 8 ^ TABLE[usize::from(crc as u8 ^ byte)]
    })
}

fn signature(at: u64, bid: u64) -> u16 {
    let mixed = (at ^ bid) as u32;
    (mixed >> 16) as u16 ^ mixed as u16
}

fn encode(coding: Coding, bytes: &mut [u8], bid: u64) {
    match coding {
        Coding::None => {}
        Coding::Permute | Coding::Hidden => {
            for byte in bytes {
                *byte = tables::R[usize::from(*byte)];
            }
        }
        Coding::Cyclic => {
            let mut word = (bid as u32 >> 16) as u16 ^ bid as u16;
            for byte in bytes {
                let mut value = byte.wrapping_add(word as u8);
                value = tables::R[usize::from(value)];
                value = value.wrapping_add((word >> 8) as u8);
                value = tables::S[usize::from(value)];
                value = value.wrapping_sub((word >> 8) as u8);
                value = tables::I[usize::from(value)];
                *byte = value.wrapping_sub(word as u8);
                word = word.wrapping_add(1);
            }
        }
    }
}

struct Writer<W> {
    out: W,
    at: u64,
    layout: Layout,
    coding: Coding,
    page_entries: usize,
    block_data: usize,
    is_packed: bool,
    is_shared: bool,
    seen: HashMap<Vec<u8>, u64>,
    blocks: Vec<(u64, u64, u16)>,
    nodes: Vec<(u32, u64, u64, u32)>,
    parts: Vec<Part>,
    next_block: u64,
    next_page: u64,
    next_message: u32,
    owner: u32,
}

/// A heap that is being filled: its blocks, each with its pieces.
struct Heap {
    blocks: Vec<Vec<Vec<u8>>>,
    client: u8,
    layout: Layout,
    limit: usize,
}

impl Heap {
    fn new<W>(client: u8, writer: &Writer<W>) -> Self {
        Self {
            blocks: vec![Vec::new()],
            client,
            layout: writer.layout,
            limit: writer.max_data(),
        }
    }

    fn start(index: usize) -> usize {
        match index {
            0 => 12,
            index if index % 128 == 8 => 66,
            _ => 2,
        }
    }

    fn size(&self, index: usize, extra: Option<usize>) -> usize {
        let pieces = &self.blocks[index];
        let data = pieces.iter().map(Vec::len).sum::<usize>() + extra.unwrap_or(0);
        let count = pieces.len() + usize::from(extra.is_some());
        (Self::start(index) + data).next_multiple_of(2) + 4 + 2 * (count + 1)
    }

    fn add(&mut self, piece: Vec<u8>) -> u32 {
        assert!(piece.len() <= 3580);
        if piece.is_empty() {
            return 0;
        }
        let mut last = self.blocks.len() - 1;
        if self.size(last, Some(piece.len())) > self.limit {
            self.blocks.push(Vec::new());
            last += 1;
        }
        self.blocks[last].push(piece);
        let index = self.blocks[last].len() as u32;
        let shift = if self.layout == Layout::Pages4k {
            19
        } else {
            16
        };
        index << 5 | (last as u32) << shift
    }

    fn finish(self, root: u32) -> Vec<Vec<u8>> {
        let client = self.client;
        let blocks = self.blocks.into_iter().enumerate();
        blocks
            .map(|(index, pieces)| {
                let mut block = vec![0; Self::start(index)];
                if index == 0 {
                    block[2] = 0xec;
                    block[3] = client;
                    block[4..8].copy_from_slice(&root.to_le_bytes());
                }
                let mut starts = Vec::new();
                for piece in &pieces {
                    starts.push(block.len() as u16);
                    block.extend(piece);
                }
                starts.push(block.len() as u16);
                if block.len() % 2 == 1 {
                    block.push(0);
                }
                let map = block.len() as u16;
                block[..2].copy_from_slice(&map.to_le_bytes());
                block.extend((pieces.len() as u16).to_le_bytes());
                block.extend([0, 0]);
                block.extend(starts.into_iter().flat_map(u16::to_le_bytes));
                block
            })
            .collect()
    }
}

/// A node inside another that is being made.
type Inside = (u32, u64, u64);

impl<W: Write + Seek> Writer<W> {
    fn is_wide(&self) -> bool {
        self.layout != Layout::Ansi
    }

    fn place(&self, value: u64) -> Vec<u8> {
        if self.is_wide() {
            value.to_le_bytes().to_vec()
        } else {
            u32::try_from(value).unwrap().to_le_bytes().to_vec()
        }
    }

    fn write_at(&mut self, at: u64, bytes: &[u8]) {
        self.out.seek(SeekFrom::Start(at)).unwrap();
        self.out.write_all(bytes).unwrap();
    }

    /// A place for so many bytes. The pages of the map stay free.
    fn room(&mut self, size: usize, step: u64) -> u64 {
        let (first, every, page) = match self.layout {
            Layout::Pages4k => (0x22000, 16_678_912, 4096),
            _ => (0x4400, 253_952, 512),
        };
        let mut at = self.at.next_multiple_of(step);
        let end = at + size as u64;
        let map = first + (end - first) / every * every;
        if map + page > at && map < end {
            at = (map + page).next_multiple_of(step);
        }
        self.at = at + size as u64;
        at
    }

    fn block(&mut self, data: &[u8], what: What) -> u64 {
        assert_ne!(data.len(), 0);
        if self.is_shared
            && let Some(bid) = self.seen.get(data)
        {
            return *bid;
        }
        let bid = self.next_block | if what == What::Data { 0 } else { 2 };
        if self.is_shared {
            self.seen.insert(data.to_vec(), bid);
        }
        self.next_block += 4;
        let mut stored = data.to_vec();
        let mut full = 0;
        if self.layout == Layout::Pages4k {
            full = data.len() as u16;
            if self.is_packed {
                let packed = miniz_oxide::deflate::compress_to_vec(data, 6);
                if packed.len() < data.len() {
                    stored = packed;
                }
            }
        }
        if what == What::Data && stored.len() == data.len() {
            encode(self.coding, &mut stored, bid);
        }
        let size = stored.len() as u16;
        let (trailer, step) = match self.layout {
            Layout::Ansi => (12, 64),
            Layout::Unicode => (16, 64),
            Layout::Pages4k => (24, 512),
        };
        let whole = (stored.len() + trailer).next_multiple_of(step);
        let at = self.room(whole, step as u64);
        let sum = crc(&stored);
        stored.resize(whole - trailer, 0);
        stored.extend(size.to_le_bytes());
        stored.extend(signature(at, bid).to_le_bytes());
        if self.is_wide() {
            stored.extend(sum.to_le_bytes());
            stored.extend(bid.to_le_bytes());
        } else {
            stored.extend((bid as u32).to_le_bytes());
            stored.extend(sum.to_le_bytes());
        }
        if self.layout == Layout::Pages4k {
            stored.extend([0; 2]);
            stored.extend(full.to_le_bytes());
            stored.extend([0; 4]);
        }
        assert_eq!(stored.len(), whole);
        self.write_at(at, &stored);
        self.blocks.push((bid, at, size));
        self.parts.push(Part {
            what,
            node: self.owner,
            range: at..at + whole as u64,
        });
        bid
    }

    fn max_block_data(&self) -> usize {
        match self.layout {
            Layout::Ansi => 8180,
            Layout::Unicode => 8176,
            Layout::Pages4k => 65_512,
        }
    }

    /// The number of the blocks, or of the tree of them.
    fn tree(&mut self, blocks: Vec<u64>, total: u64) -> u64 {
        if blocks.len() <= 1 {
            return blocks.first().copied().unwrap_or(0);
        }
        let in_one = (self.max_block_data() - 8) / if self.is_wide() { 8 } else { 4 };
        let in_one = in_one.min(self.block_data);
        let mut level = blocks;
        for number in 1..=2_u8 {
            let mut next = Vec::new();
            for children in level.chunks(in_one) {
                let mut list = vec![1, number];
                list.extend((children.len() as u16).to_le_bytes());
                list.extend((total as u32).to_le_bytes());
                list.extend(children.iter().flat_map(|child| self.place(*child)));
                next.push(self.block(&list, What::List));
            }
            level = next;
            if level.len() == 1 {
                break;
            }
        }
        assert_eq!(level.len(), 1);
        level[0]
    }

    fn data(&mut self, bytes: &[u8]) -> u64 {
        let size = self.max_data();
        let blocks = bytes
            .chunks(size)
            .map(|chunk| self.block(chunk, What::Data));
        let blocks = blocks.collect();
        self.tree(blocks, bytes.len() as u64)
    }

    fn fill(&mut self, size: u64) -> u64 {
        let most = self.max_data();
        let mut blocks = Vec::new();
        let mut at = 0;
        while at < size {
            let length = usize::try_from(size - at).map_or(most, |left| left.min(most));
            let data = filling(at, length);
            blocks.push(self.block(&data, What::Data));
            at += length as u64;
        }
        self.tree(blocks, size)
    }

    fn sub_nodes(&mut self, mut nodes: Vec<Inside>) -> u64 {
        if nodes.is_empty() {
            return 0;
        }
        nodes.sort_unstable();
        let head = if self.is_wide() {
            vec![0; 4]
        } else {
            Vec::new()
        };
        let entry = if self.is_wide() { 24 } else { 12 };
        let in_one = ((self.max_block_data() - 8) / entry).min(self.page_entries);
        let mut leaves = Vec::new();
        for some in nodes.chunks(in_one) {
            let mut block = vec![2, 0];
            block.extend((some.len() as u16).to_le_bytes());
            block.extend(&head);
            for (nid, data, sub) in some {
                for value in [u64::from(*nid), *data, *sub] {
                    block.extend(self.place(value));
                }
            }
            leaves.push((some[0].0, self.block(&block, What::Nodes)));
        }
        if let [(_, only)] = leaves.as_slice() {
            return *only;
        }
        let mut block = vec![2, 1];
        block.extend((leaves.len() as u16).to_le_bytes());
        block.extend(&head);
        for (nid, leaf) in leaves {
            block.extend(self.place(u64::from(nid)));
            block.extend(self.place(leaf));
        }
        self.block(&block, What::Nodes)
    }

    /// A tree of records in a heap.
    fn records(heap: &mut Heap, key: usize, data: usize, records: Vec<Vec<u8>>) -> u32 {
        let mut level = records;
        let mut levels = 0_u8;
        let root = loop {
            let size = level.first().map_or(1, Vec::len);
            let pieces = level.chunks(3580 / size).map(<[Vec<u8>]>::concat);
            let pieces = pieces.collect::<Vec<_>>();
            let hids = pieces.into_iter().map(|piece| {
                let first = piece[..key].to_vec();
                (first, heap.add(piece))
            });
            let hids = hids.collect::<Vec<_>>();
            match hids.as_slice() {
                [] => break 0,
                [(_, only)] => break *only,
                _ => {}
            }
            levels += 1;
            let index = hids.into_iter().map(|(mut record, hid)| {
                record.extend(hid.to_le_bytes());
                record
            });
            level = index.collect();
        };
        let mut header = vec![0xb5, key as u8, data as u8, levels];
        header.extend(root.to_le_bytes());
        heap.add(header)
    }

    /// The type of a value, its bytes, and whether they are always in the heap or a node.
    fn bytes_of(value: &Val) -> (u16, Vec<u8>, bool) {
        match value {
            Val::I32(value) => (0x0003, value.to_le_bytes().to_vec(), false),
            Val::I64(value) => (0x0014, value.to_le_bytes().to_vec(), false),
            Val::Bool(value) => (0x000b, vec![u8::from(*value)], false),
            Val::Time(value) => (0x0040, value.to_le_bytes().to_vec(), false),
            Val::Str(text) => {
                let bytes = text.encode_utf16().flat_map(u16::to_le_bytes);
                (0x001f, bytes.collect(), true)
            }
            Val::Str8(bytes) => (0x001e, bytes.clone(), true),
            Val::Bin(bytes) => (0x0102, bytes.clone(), true),
            Val::ManyStr(all) => {
                let all = all.iter().map(|text| {
                    let bytes = text.encode_utf16().flat_map(u16::to_le_bytes);
                    bytes.collect()
                });
                let (_, bytes, _) = Self::bytes_of(&Val::ManyBin(all.collect()));
                (0x101f, bytes, true)
            }
            Val::ManyBin(all) => {
                let mut bytes = (all.len() as u32).to_le_bytes().to_vec();
                let mut at = 4 + all.len() * 4;
                for one in all {
                    bytes.extend((at as u32).to_le_bytes());
                    at += one.len();
                }
                bytes.extend(all.concat());
                (0x1102, bytes, true)
            }
            Val::Object(nid, size) => {
                let bytes = [nid.to_le_bytes(), size.to_le_bytes()].concat();
                (0x000d, bytes, true)
            }
            Val::Fill(_) => (0x0102, Vec::new(), true),
            Val::Dangling(kind) => (*kind, Vec::new(), true),
        }
    }

    /// Puts a value into the heap or, when it is too large, into a node of its own.
    fn keep(
        &mut self,
        heap: &mut Heap,
        inside: &mut Vec<Inside>,
        value: &Val,
        bytes: Vec<u8>,
    ) -> u32 {
        let nid = (inside.len() as u32 + 0x400) << 5 | 0x1f;
        match value {
            Val::Dangling(_) => 0x7fff_ffff,
            Val::Fill(size) => {
                let data = self.fill(*size);
                inside.push((nid, data, 0));
                nid
            }
            _ if bytes.len() > 3580 => {
                let data = self.data(&bytes);
                inside.push((nid, data, 0));
                nid
            }
            _ => heap.add(bytes),
        }
    }

    /// Writes properties and the nodes in the same node.
    fn props(&mut self, props: &Props, mut inside: Vec<Inside>) -> (u64, u64) {
        let mut heap = Heap::new(0xbc, self);
        // The header is the first piece in every file.
        let mut records = Vec::new();
        for (id, value) in props {
            let (kind, bytes, is_long) = Self::bytes_of(value);
            let value = if is_long || bytes.len() > 4 {
                self.keep(&mut heap, &mut inside, value, bytes)
            } else {
                let mut inline = [0; 4];
                inline[..bytes.len()].copy_from_slice(&bytes);
                u32::from_le_bytes(inline)
            };
            let mut record = id.to_le_bytes().to_vec();
            record.extend(kind.to_le_bytes());
            record.extend(value.to_le_bytes());
            records.push(record);
        }
        let root = Self::records(&mut heap, 2, 6, records);
        let data = self.heap(heap, root);
        (data, self.sub_nodes(inside))
    }

    fn heap(&mut self, heap: Heap, root: u32) -> u64 {
        let blocks = heap.finish(root);
        let total = blocks.iter().map(|block| block.len() as u64).sum();
        let blocks = blocks.iter().map(|block| self.block(block, What::Data));
        let blocks = blocks.collect();
        self.tree(blocks, total)
    }

    /// Writes a table: a row for each number.
    fn table(&mut self, rows: &[(u32, Props)]) -> (u64, u64) {
        let mut kinds = BTreeMap::from([(0x67f2, 0x0003_u16), (0x67f3, 0x0003)]);
        for (id, value) in rows.iter().flat_map(|(_, props)| props) {
            kinds.insert(*id, Self::bytes_of(value).0);
        }
        let width = |kind: u16| match kind {
            0x000b => 1,
            0x0014 | 0x0040 => 8,
            _ => 4,
        };
        // Those of 8 and 4 bytes come first, but the number of the row before all.
        let mut order = kinds.into_iter().collect::<Vec<_>>();
        order.sort_by_key(|(id, kind)| (*id < 0x67f2 || *id > 0x67f3, width(*kind) == 1, *id));
        let mut columns = Vec::new();
        let mut at = 0_usize;
        for (index, (id, kind)) in order.iter().enumerate() {
            columns.push((*id, *kind, at, index));
            at += width(*kind);
        }
        let fours = columns.iter().filter(|(_, kind, ..)| width(*kind) > 1);
        let fours = fours.map(|(_, kind, ..)| width(*kind)).sum::<usize>();
        let ones = at;
        let row_size = ones + columns.len().div_ceil(8);

        let mut heap = Heap::new(0x7c, self);
        let mut inside = Vec::new();
        let mut matrix = Vec::new();
        let mut index = Vec::new();
        for (place, (nid, props)) in rows.iter().enumerate() {
            let mut row = vec![0; row_size];
            let own = props
                .clone()
                .into_iter()
                .chain([(0x67f2, Val::I32(nid.cast_signed())), (0x67f3, Val::I32(1))]);
            for (id, value) in own {
                let (_, kind, at, bit) = columns.iter().find(|own| own.0 == id).unwrap();
                let (_, bytes, is_long) = Self::bytes_of(&value);
                let bytes = if is_long {
                    self.keep(&mut heap, &mut inside, &value, bytes)
                        .to_le_bytes()
                        .to_vec()
                } else {
                    bytes
                };
                row[*at..at + width(*kind)].copy_from_slice(&bytes);
                row[ones + bit / 8] |= 0x80 >> (bit % 8);
            }
            matrix.push(row);
            let mut record = nid.to_le_bytes().to_vec();
            if self.is_wide() {
                record.extend((place as u32).to_le_bytes());
            } else {
                record.extend((place as u16).to_le_bytes());
            }
            index.push(record);
        }
        index.sort_by_key(|record| u32::from_le_bytes(*record.first_chunk().unwrap()));
        let rows = if matrix.len() * row_size > 3580 {
            let in_one = self.max_data() / row_size;
            let blocks = matrix.chunks(in_one).map(|rows| {
                let mut block = rows.concat();
                // Rows do not go over the end of a block, and all but the last are full.
                if rows.len() == in_one {
                    block.resize(self.max_data(), 0);
                }
                self.block(&block, What::Data)
            });
            let blocks = blocks.collect();
            let data = self.tree(blocks, 0);
            inside.push((0x3f, data, 0));
            0x3f
        } else {
            heap.add(matrix.concat())
        };
        let data = if self.is_wide() { 4 } else { 2 };
        let index = Self::records(&mut heap, 4, data, index);
        let mut info = vec![0x7c, columns.len() as u8];
        for end in [fours, fours, ones, row_size] {
            info.extend((end as u16).to_le_bytes());
        }
        info.extend(index.to_le_bytes());
        info.extend(rows.to_le_bytes());
        info.extend([0; 4]);
        columns.sort_by_key(|(id, kind, ..)| (*id, *kind));
        for (id, kind, at, bit) in &columns {
            info.extend(kind.to_le_bytes());
            info.extend(id.to_le_bytes());
            info.extend((*at as u16).to_le_bytes());
            info.extend([width(*kind) as u8, *bit as u8]);
        }
        let root = heap.add(info);
        let data = self.heap(heap, root);
        (data, self.sub_nodes(inside))
    }

    fn message(&mut self, message: &Message) -> (u64, u64) {
        let mut inside = Vec::new();
        if !message.recipients.is_empty() {
            let rows = message.recipients.iter().enumerate();
            let rows = rows.map(|(index, props)| (index as u32, props.clone()));
            let (data, sub) = self.table(&rows.collect::<Vec<_>>());
            inside.push((0x692, data, sub));
        }
        if !message.attachments.is_empty() {
            let mut rows = Vec::new();
            for (index, attachment) in message.attachments.iter().enumerate() {
                let nid = (index as u32 + 0x401) << 5 | 5;
                let named = [0x3704, 0x3705, 0x3707, 0x0e20];
                let row = attachment.props.iter().filter(|(id, _)| named.contains(id));
                rows.push((nid, row.map(|(id, value)| (*id, value.clone())).collect()));
                if attachment.is_missing {
                    continue;
                }
                let mut props = attachment.props.clone();
                let mut within = Vec::new();
                if let Some(message) = &attachment.message {
                    let own = 0x8004;
                    let (data, sub) = self.message(message);
                    within.push((own, data, sub));
                    props.insert(0x3701, Val::Object(own, 0));
                }
                let (data, sub) = self.props(&props, within);
                inside.push((nid, data, sub));
            }
            let (data, sub) = self.table(&rows);
            inside.push((0x671, data, sub));
        }
        self.props(&message.props, inside)
    }

    fn folder(&mut self, folder: Folder, parent: u32) {
        self.owner = folder.nid;
        let (data, sub) = self.props(&folder.props, Vec::new());
        self.nodes.push((folder.nid, data, sub, parent));
        let mut rows = Vec::new();
        for message in &folder.messages {
            let nid = self.next_message << 5 | 4;
            self.next_message += 1;
            if !message.is_unlisted {
                let named = [0x001a, 0x0037, 0x0e06, 0x0e07, 0x0e08, 0x0039];
                let row = message.props.iter().filter(|(id, _)| named.contains(id));
                rows.push((nid, row.map(|(id, value)| (*id, value.clone())).collect()));
            }
            if !message.is_missing {
                self.owner = nid;
                let (data, sub) = self.message(message);
                let parent = message.parent.unwrap_or(folder.nid);
                self.nodes.push((nid, data, sub, parent));
            }
        }
        for (kind, rows) in [
            (0x0e, rows),
            (0x0f, Vec::new()),
            (
                0x0d,
                folder
                    .folders
                    .iter()
                    .map(|folder| (folder.nid, folder.props.clone()))
                    .collect::<Vec<_>>(),
            ),
        ] {
            let nid = folder.nid & !0x1f | kind;
            self.owner = nid;
            let (data, sub) = self.table(&rows);
            self.nodes.push((nid, data, sub, 0));
        }
        for inner in folder.folders {
            self.folder(inner, folder.nid);
        }
    }

    fn names(&mut self, names: &[([u8; 16], String, u16)], numbers: &[([u8; 16], u32, u16)]) {
        if names.is_empty() && numbers.is_empty() {
            return;
        }
        let mut groups = Vec::<u8>::new();
        let (mut entries, mut strings) = (Vec::new(), Vec::new());
        for (index, (group, name, number)) in names.iter().enumerate() {
            groups.extend(group);
            entries.extend((strings.len() as u32).to_le_bytes());
            let own = if *group == outlook::PUBLIC {
                2
            } else {
                index as u16 + 3
            };
            entries.extend((own << 1 | 1).to_le_bytes());
            entries.extend((number - 0x8000).to_le_bytes());
            let bytes = name.encode_utf16().flat_map(u16::to_le_bytes);
            let bytes = bytes.collect::<Vec<_>>();
            strings.extend((bytes.len() as u32).to_le_bytes());
            strings.extend(&bytes);
            strings.resize(strings.len().next_multiple_of(4), 0);
        }
        for (group, name, number) in numbers {
            let known = groups.chunks(16).position(|own| own == group);
            let index = known.unwrap_or_else(|| {
                groups.extend(group);
                groups.len() / 16 - 1
            });
            entries.extend(name.to_le_bytes());
            entries.extend(((index as u16 + 3) << 1).to_le_bytes());
            entries.extend((number - 0x8000).to_le_bytes());
        }
        self.owner = 0x61;
        let (data, sub) = self.props(
            &props([
                (1, Val::I32(251)),
                (2, Val::Bin(groups)),
                (3, Val::Bin(entries)),
                (4, Val::Bin(strings)),
            ]),
            Vec::new(),
        );
        self.nodes.push((0x61, data, sub, 0));
    }

    /// Writes one page, and gives its number and place.
    fn page(&mut self, kind: u8, level: u8, entry: usize, entries: &[Vec<u8>]) -> (u64, u64) {
        let (size, count, trailer) = match self.layout {
            Layout::Ansi => (512, 496, 500),
            Layout::Unicode => (512, 488, 496),
            Layout::Pages4k => (4096, 4056, 4072),
        };
        let bid = self.next_page;
        self.next_page += 1;
        let at = self.room(size, size as u64);
        let mut page = entries.concat();
        page.resize(count, 0);
        let most = count / entry;
        if self.layout == Layout::Pages4k {
            page.extend((entries.len() as u16).to_le_bytes());
            page.extend((most as u16).to_le_bytes());
        } else {
            page.extend([entries.len() as u8, most as u8]);
        }
        page.extend([entry as u8, level]);
        page.resize(trailer, 0);
        let sum = crc(&page);
        page.extend([kind, kind]);
        page.extend(signature(at, bid).to_le_bytes());
        if self.is_wide() {
            page.extend(sum.to_le_bytes());
            page.extend(bid.to_le_bytes());
        } else {
            page.extend((bid as u32).to_le_bytes());
            page.extend(sum.to_le_bytes());
        }
        page.resize(size, 0);
        self.write_at(at, &page);
        let what = if kind == 0x80 {
            What::BlockPage(level)
        } else {
            What::NodePage(level)
        };
        self.parts.push(Part {
            what,
            node: 0,
            range: at..at + size as u64,
        });
        (bid, at)
    }

    fn pages(&mut self, kind: u8, entries: Vec<Vec<u8>>) -> (u64, u64) {
        let room = if self.layout == Layout::Pages4k {
            4056
        } else if self.is_wide() {
            488
        } else {
            496
        };
        let wide = self.place(0).len();
        let mut level = entries;
        let mut number = 0;
        loop {
            let size = level.first().map_or(24, Vec::len);
            let in_one = (room / size).min(self.page_entries);
            let mut next = Vec::new();
            let mut last = (0, 0);
            let chunks = if level.is_empty() {
                vec![Vec::new()]
            } else {
                level.chunks(in_one).map(<[_]>::to_vec).collect()
            };
            for some in &chunks {
                last = self.page(kind, number, size, some);
                let mut entry = some
                    .first()
                    .map_or(vec![0; wide], |first| first[..wide].to_vec());
                entry.extend(self.place(last.0));
                entry.extend(self.place(last.1));
                next.push(entry);
            }
            if next.len() == 1 {
                return last;
            }
            level = next;
            number += 1;
        }
    }

    fn finish(mut self, client: [u8; 2], version: Option<u16>) -> Vec<Part> {
        let mut blocks = std::mem::take(&mut self.blocks);
        blocks.sort_unstable();
        let blocks = blocks.into_iter().map(|(bid, at, size)| {
            let mut entry = [self.place(bid), self.place(at)].concat();
            entry.extend(size.to_le_bytes());
            entry.extend(2_u16.to_le_bytes());
            entry.resize(if self.is_wide() { 24 } else { 12 }, 0);
            entry
        });
        let blocks = blocks.collect();
        let mut nodes = std::mem::take(&mut self.nodes);
        nodes.sort_unstable();
        let nodes = nodes.into_iter().map(|(nid, data, sub, parent)| {
            let mut entry = [u64::from(nid), data, sub]
                .map(|value| self.place(value))
                .concat();
            entry.extend(parent.to_le_bytes());
            entry.resize(if self.is_wide() { 32 } else { 16 }, 0);
            entry
        });
        let nodes = nodes.collect();
        let blocks = self.pages(0x80, blocks);
        let nodes = self.pages(0x81, nodes);
        let end = self.at.next_multiple_of(4096);
        let version = version.unwrap_or(match self.layout {
            Layout::Ansi => 15,
            Layout::Unicode => 23,
            Layout::Pages4k => 36,
        });
        let header = header(
            self.layout,
            self.coding,
            client,
            version,
            [nodes, blocks],
            end,
        );
        self.write_at(0, &header);
        self.parts.push(Part {
            what: What::Header,
            node: 0,
            range: 0..header.len() as u64,
        });
        // Up to its end, if there is room behind the last page.
        if self.at < end {
            self.write_at(end - 1, &[0]);
        }
        self.out.flush().unwrap();
        self.parts
    }
}

impl<W> Writer<W> {
    fn max_data(&self) -> usize {
        let most = match self.layout {
            Layout::Ansi => 8180,
            Layout::Unicode => 8176,
            Layout::Pages4k => 65_512,
        };
        most.min(self.block_data.max(4096))
    }
}

fn header(
    layout: Layout,
    coding: Coding,
    client: [u8; 2],
    version: u16,
    roots: [(u64, u64); 2],
    end: u64,
) -> Vec<u8> {
    let mut header = vec![0; if layout == Layout::Ansi { 512 } else { 564 }];
    header[..4].copy_from_slice(b"!BDN");
    header[8..10].copy_from_slice(&client);
    header[10..12].copy_from_slice(&version.to_le_bytes());
    header[12] = 19;
    header[14..16].copy_from_slice(&[1, 1]);
    let coding = match coding {
        Coding::None | Coding::Hidden => 0,
        Coding::Permute => 1,
        Coding::Cyclic => 2,
    };
    if layout == Layout::Ansi {
        header[168..172].copy_from_slice(&(end as u32).to_le_bytes());
        for (index, (bid, at)) in roots.into_iter().enumerate() {
            header[184 + index * 8..][..4].copy_from_slice(&(bid as u32).to_le_bytes());
            header[188 + index * 8..][..4].copy_from_slice(&(at as u32).to_le_bytes());
        }
        header[200] = 2;
        header[204..460].fill(0xff);
        header[460..462].copy_from_slice(&[0x80, coding]);
    } else {
        header[184..192].copy_from_slice(&end.to_le_bytes());
        for (index, (bid, at)) in roots.into_iter().enumerate() {
            header[216 + index * 16..][..8].copy_from_slice(&bid.to_le_bytes());
            header[224 + index * 16..][..8].copy_from_slice(&at.to_le_bytes());
        }
        header[248] = 2;
        header[256..512].fill(0xff);
        header[512..514].copy_from_slice(&[0x80, coding]);
        let sum = crc(&header[8..524]);
        header[524..528].copy_from_slice(&sum.to_le_bytes());
    }
    let sum = crc(&header[8..479]);
    header[4..8].copy_from_slice(&sum.to_le_bytes());
    header
}

/// The bytes a [`Val::Fill`] has from `at` on.
pub fn filling(at: u64, length: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(length + 8);
    let mut word = at / 8;
    while bytes.len() < length + 8 {
        bytes.extend(word.wrapping_mul(0x9e37_79b9_7f4a_7c15).to_le_bytes());
        word += 1;
    }
    let start = (at % 8) as usize;
    bytes[start..start + length].to_vec()
}

/// Makes the checksums right again after bytes were changed, so that a test gets past them.
pub fn mend(made: &mut Made, layout: Layout) {
    for part in &made.parts {
        let range = part.range.start as usize..part.range.end as usize;
        let Some(bytes) = made.bytes.get_mut(range) else {
            continue;
        };
        match part.what {
            What::Header => {
                if layout != Layout::Ansi {
                    let sum = crc(&bytes[8..524]);
                    bytes[524..528].copy_from_slice(&sum.to_le_bytes());
                }
                let sum = crc(&bytes[8..479]);
                bytes[4..8].copy_from_slice(&sum.to_le_bytes());
            }
            What::BlockPage(_) | What::NodePage(_) => {
                let (end, at) = match layout {
                    Layout::Ansi => (500, 508),
                    Layout::Unicode => (496, 500),
                    Layout::Pages4k => (4072, 4076),
                };
                let sum = crc(&bytes[..end]);
                bytes[at..at + 4].copy_from_slice(&sum.to_le_bytes());
            }
            What::Data | What::List | What::Nodes => {
                let (trailer, at) = match layout {
                    Layout::Ansi => (12, 8),
                    Layout::Unicode => (16, 4),
                    Layout::Pages4k => (24, 4),
                };
                let start = bytes.len() - trailer;
                let size = usize::from(u16::from_le_bytes([bytes[start], bytes[start + 1]]));
                let sum = crc(&bytes[..size.min(start)]);
                bytes[start + at..][..4].copy_from_slice(&sum.to_le_bytes());
            }
        }
    }
}
