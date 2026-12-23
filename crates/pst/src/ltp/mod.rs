//! The middle layer of a .pst file ([MS-PST] 2.3): what is inside a node. A heap of small pieces, a tree of
//! records in it, and on those the properties of a thing ([`Props`]) and tables ([`Table`]).

mod bth;
mod heap;
mod props;
mod table;

pub(crate) use heap::is_heap;
pub(crate) use props::{MAX_VALUE, Props, Value};
pub(crate) use table::Table;

/// A piece in the heap, or a node inside this node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Heap(u32),
    Node(u32),
}

/// What an `HNID` names; `None` for nothing (2.3.3.2).
const fn place_of(hnid: u32) -> Option<Place> {
    if hnid == 0 {
        None
    } else if hnid.trailing_zeros() >= 5 {
        Some(Place::Heap(hnid))
    } else {
        Some(Place::Node(hnid))
    }
}
