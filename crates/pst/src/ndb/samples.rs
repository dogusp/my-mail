//! The samples of [MS-PST] 3: every structure, as Microsoft wrote it down.

use std::io::Cursor;

use super::header::{Header, PageRef, SIZE};
use super::page::Page;
use super::{Block, Format, Ndb, Node, Tree, crc, signature, u16_at, u32_at, u64_at};
use crate::ltp::{Props, Table, Value};

/// A sample: where it stood in its file, and its bytes.
fn sample(text: &str) -> (u64, Vec<u8>) {
    let mut lines = text.lines().filter(|line| !line.starts_with('#'));
    let hex = |text: &str| usize::from_str_radix(text, 16).unwrap();
    let (at, size) = lines.next().unwrap()[1..].split_once(' ').unwrap();
    let mut bytes = vec![0; hex(size)];
    for line in lines {
        let (start, row) = line.split_once(' ').unwrap();
        for index in 0..row.len() / 2 {
            bytes[hex(start) + index] = u8::try_from(hex(&row[index * 2..][..2])).unwrap();
        }
    }
    (hex(at) as u64, bytes)
}

macro_rules! sample {
    ($name:literal) => {
        sample(include_str!(concat!("../../tests/spec/", $name, ".txt")))
    };
}

/// A file that has one block, in memory only.
fn with_block(data: Vec<u8>) -> (Ndb<Cursor<Vec<u8>>>, Node) {
    let mut bytes = sample!("header").1;
    bytes.resize(SIZE, 0);
    let mut ndb = Ndb::open(Cursor::new(bytes)).unwrap();
    let block = Block {
        data: data.into(),
        is_doubtful: false,
    };
    ndb.blocks.put(4, block);
    (ndb, Node { data: 4, sub: 0 })
}

#[test]
fn a_header() {
    let (_, bytes) = sample!("header");
    let header = Header::read(&bytes).unwrap();
    assert_eq!(header.format, Format::Unicode);
    assert_eq!(header.crypt, super::Crypt::Permute);
    assert!(!header.is_doubtful && !header.is_working_copy);
    assert_eq!(header.unique, 0x45);
    assert_eq!(header.size, 0x009f_2400);
    assert_eq!(
        header.nodes,
        PageRef {
            bid: 0x24b,
            offset: 0x0090_5200
        }
    );
    // Both checksums cover what they should.
    for at in 8..SIZE {
        let mut changed = bytes.clone();
        changed.resize(SIZE, 0);
        changed[at] ^= 1;
        let is_covered = !(524..).contains(&at) || at < 528;
        let read = Header::read(&changed);
        assert!(
            read.map_or(is_covered, |read| read.is_doubtful == is_covered),
            "{at}"
        );
    }
}

#[test]
fn pages() {
    let (at, bytes) = sample!("inner-page");
    let (page, is_doubtful) = Page::read(bytes.clone(), at, Tree::Nodes, Format::Unicode).unwrap();
    assert_eq!((page.level, page.bid, is_doubtful), (1, 0x206, false));
    assert_eq!(page.keys(), [0x21, 0x60f, 0x8022]);
    assert_eq!(page.child(1, Format::Unicode), Some((0x141, 0x7000)));
    // At another place its signature is wrong, and as a page of the other tree it is none.
    assert!(
        Page::read(bytes.clone(), at + 512, Tree::Nodes, Format::Unicode)
            .unwrap()
            .1
    );
    assert!(Page::read(bytes, at, Tree::Blocks, Format::Unicode).is_err());

    let (at, bytes) = sample!("nodes-page");
    let (page, is_doubtful) = Page::read(bytes, at, Tree::Nodes, Format::Unicode).unwrap();
    assert_eq!((page.level, page.bid, is_doubtful), (0, 0x6b, false));
    let node = page.node(5, Format::Unicode).unwrap();
    assert_eq!(
        (node.nid, node.node, node.parent),
        (0x692, Node { data: 0x14, sub: 0 }, 0)
    );

    let (at, bytes) = sample!("blocks-page");
    let (page, is_doubtful) = Page::read(bytes, at, Tree::Blocks, Format::Unicode).unwrap();
    assert_eq!((page.level, page.bid, is_doubtful), (1, 0x246, false));
    assert_eq!(page.keys().len(), 8);
    assert_eq!(page.child(7, Format::Unicode), Some((0x244, 0x008f_fc00)));
}

#[test]
fn blocks() {
    for (at, bytes) in [sample!("list-block"), sample!("sub-nodes")] {
        let end = bytes.len() - 16;
        let size = u16_at(&bytes, end).unwrap();
        let bid = u64_at(&bytes, end + 8).unwrap();
        assert_eq!(u16_at(&bytes, end + 2), Some(signature(at, bid)));
        assert_eq!(
            u32_at(&bytes, end + 4),
            Some(crc::crc32(&bytes[..usize::from(size)]))
        );
    }
}

#[test]
fn a_node_inside_a_node() {
    let (_, bytes) = sample!("sub-nodes");
    let (mut ndb, _) = with_block(bytes);
    let block = ndb.blocks.get(&4).unwrap();
    // The number says that it is no data.
    ndb.blocks.put(6, block);
    let node = Node {
        data: 0x1380,
        sub: 0,
    };
    assert_eq!(ndb.sub_node(6, 0x817f).unwrap(), Some(node));
    assert_eq!(ndb.sub_node(6, 0x8180).unwrap(), None);
    assert_eq!(ndb.sub_nodes(6, 0x1f, 9).unwrap(), [(0x817f, node)]);
}

#[test]
fn a_list_of_blocks() {
    let (_, bytes) = sample!("list-block");
    let (mut ndb, _) = with_block(bytes);
    let block = ndb.blocks.get(&4).unwrap();
    ndb.blocks.put(6, block);
    // The file is not large enough for so many.
    assert_eq!(ndb.leaves(6).unwrap().1, Some(crate::Damage::Block));
    ndb.len = 0x005a_6800;
    let (leaves, damage) = ndb.leaves(6).unwrap();
    assert_eq!(damage, None);
    assert_eq!((leaves.len(), leaves[0], leaves[52]), (53, 0x15c, 0x230));
}

#[test]
fn the_properties_of_a_store() {
    let (_, bytes) = sample!("props");
    let (mut ndb, node) = with_block(bytes);
    let props = Props::open(&mut ndb, node).unwrap();
    let name = props.get(&mut ndb, 0x3001).unwrap().unwrap();
    assert_eq!(name.text(None).as_deref(), Some("UNICODE1"));
    let top = props.get(&mut ndb, 0x35e0).unwrap().unwrap();
    assert_eq!(
        crate::entry_id::node_of(&top.bytes().unwrap()),
        Some(0x8022)
    );
    let password = props.get(&mut ndb, 0x67ff).unwrap();
    assert_eq!(password, Some(Value::Number(0)));
    assert_eq!(props.get(&mut ndb, 0x6633).unwrap(), Some(Value::Yes(true)));
    assert_eq!(props.get(&mut ndb, 0x3002).unwrap(), None);
    assert!(props.has(0x35df) && !props.has(0));
}

#[test]
fn a_table_of_folders() {
    let (_, bytes) = sample!("table");
    let (mut ndb, node) = with_block(bytes);
    let table = Table::open(&mut ndb, node).unwrap();
    let rows = table.row_ids(&mut ndb, 0).unwrap();
    assert_eq!(rows, [(0x2223, 2), (0x8022, 0), (0x8042, 1)]);
    assert_eq!(table.row_ids(&mut ndb, 0x8023).unwrap(), [(0x8042, 1)]);
    assert_eq!(table.row_ids(&mut ndb, 0x8043).unwrap(), []);
    assert!(table.has_row(&mut ndb, 0x8022).unwrap());
    assert!(!table.has_row(&mut ndb, 0x8021).unwrap());
    let names = rows.into_iter().map(|(id, place)| {
        let row = table.row(&mut ndb, place).unwrap();
        let own = table.cell(&mut ndb, &row, 0x67f2).unwrap();
        assert_eq!(own, Some(Value::Number(i64::from(id))));
        // A cell that is not there, and a column that is not.
        assert_eq!(table.cell(&mut ndb, &row, 0x3613).unwrap(), None);
        assert_eq!(table.cell(&mut ndb, &row, 0x0001).unwrap(), None);
        let name = table.cell(&mut ndb, &row, 0x3001).unwrap().unwrap();
        name.text(None).unwrap()
    });
    let names = names.collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "SPAM Search Folder 2",
            "Top of Personal Folders",
            "Search Root"
        ]
    );
    assert!(table.row(&mut ndb, 3).is_err());
}
