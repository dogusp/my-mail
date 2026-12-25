//! The properties of a thing ([MS-PST] 2.3.3), and the values properties have ([MS-OXCDATA] 2.11).

use std::io::{Read, Seek};

use super::bth::Bth;
use super::heap::{Client, Heap};
use super::{Place, place_of};
use crate::error::{Damage, Fault, whole};
use crate::ndb::{Ndb, Node, u16_at, u32_at, u64_at};

/// The largest property that is taken into memory, except for texts.
pub(crate) const MAX_VALUE: usize = 4 * 1024 * 1024;

/// A value, as far as mail needs them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    /// A number of any size.
    Number(i64),
    /// Yes or no.
    Yes(bool),
    /// A time: units of 100 ns since 1601.
    Time(u64),
    /// Text in the code page of the message.
    Text8(Vec<u8>),
    /// Text in UTF-16.
    Text16(Vec<u8>),
    /// Bytes.
    Bytes(Vec<u8>),
    /// Several of those.
    ManyBytes(Vec<Vec<u8>>),
    /// Several texts.
    ManyTexts(Vec<Self>),
    /// A node inside this one.
    Object(u32),
    /// Another kind.
    Other,
}

impl Value {
    /// The value of the type `kind` that `bytes` are.
    pub(super) fn read(kind: u16, bytes: Vec<u8>) -> Option<Self> {
        Some(match kind {
            0x0002 => Self::Number(i64::from(u16_at(&bytes, 0)?.cast_signed())),
            0x0003 => Self::Number(i64::from(u32_at(&bytes, 0)?.cast_signed())),
            0x0014 => Self::Number(u64_at(&bytes, 0)?.cast_signed()),
            0x000b => Self::Yes(*bytes.first()? != 0),
            0x0040 => Self::Time(u64_at(&bytes, 0)?),
            0x001e => Self::Text8(bytes),
            0x001f => Self::Text16(bytes),
            0x0102 => Self::Bytes(bytes),
            0x1102 => Self::ManyBytes(many(&bytes)?),
            0x101e => Self::ManyTexts(many(&bytes)?.into_iter().map(Self::Text8).collect()),
            0x101f => Self::ManyTexts(many(&bytes)?.into_iter().map(Self::Text16).collect()),
            0x000d => Self::Object(u32_at(&bytes, 0)?),
            _ => Self::Other,
        })
    }

    /// The size of a value that is not in the heap when it has at most `inline` bytes.
    pub(super) const fn fixed_size(kind: u16) -> Option<usize> {
        match kind {
            0x000b => Some(1),
            0x0002 => Some(2),
            0x0001 | 0x0003 | 0x0004 | 0x000a => Some(4),
            0x0005 | 0x0006 | 0x0007 | 0x0014 | 0x0040 => Some(8),
            _ => None,
        }
    }
}

/// Several values of any length (2.3.3.4.2): their number, where each begins, and the values.
fn many(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    let count = u32_at(bytes, 0)? as usize;
    if count > bytes.len() / 4 {
        return None;
    }
    let start = |index: usize| {
        if index == count {
            Some(bytes.len())
        } else {
            u32_at(bytes, 4 + index * 4).map(|at| at as usize)
        }
    };
    (0..count)
        .map(|index| Some(bytes.get(start(index)?..start(index + 1)?)?.to_vec()))
        .collect::<Option<Vec<_>>>()
        // Overlapping ones could be more than there is.
        .filter(|all| all.iter().map(Vec::len).sum::<usize>() <= bytes.len())
}

/// One property as it stands in the tree.
#[derive(Debug, Clone, Copy)]
struct Entry {
    kind: u16,
    value: u32,
}

/// The properties of a thing. Their values are read when they are asked for.
#[derive(Debug)]
pub(crate) struct Props {
    heap: Heap,
    /// The node they are in.
    pub(crate) node: Node,
    /// The nodes in that one.
    pub(crate) sub: u64,
    entries: Vec<(u16, Entry)>,
    /// Some of them could not be read.
    pub(crate) damage: Option<Damage>,
}

impl Props {
    /// Opens the properties of `node`.
    pub(crate) fn open<R: Read + Seek>(ndb: &mut Ndb<R>, node: Node) -> Result<Self, Fault> {
        let heap = Heap::open(ndb, node.data, Client::Props)?;
        let tree = Bth::open(ndb, &heap, heap.root, 2, 6)?;
        let mut entries = Vec::<(u16, Entry)>::new();
        let mut damage = None;
        let mut first = 0;
        loop {
            let leaf = match whole(tree.leaf_from(ndb, &heap, first))? {
                Ok(Some(leaf)) => leaf,
                Ok(None) => break,
                Err(found) if entries.is_empty() => return Err(found.into()),
                Err(found) => {
                    damage = Some(found);
                    break;
                }
            };
            for (id, record) in leaf.records() {
                let (Ok(id), Some(kind), Some(value)) =
                    (u16::try_from(id), u16_at(record, 0), u32_at(record, 2))
                else {
                    continue;
                };
                entries.push((id, Entry { kind, value }));
                first = u64::from(id) + 1;
            }
        }
        Ok(Self {
            heap,
            node,
            sub: node.sub,
            entries,
            damage,
        })
    }

    fn entry(&self, id: u16) -> Option<Entry> {
        let index = self
            .entries
            .binary_search_by_key(&id, |(own, _)| *own)
            .ok()?;
        self.entries.get(index).map(|(_, entry)| *entry)
    }

    /// Whether there is such a property.
    pub(crate) fn has(&self, id: u16) -> bool {
        self.entry(id).is_some()
    }

    /// Whether a property is text in UTF-16.
    pub(crate) fn is_wide(&self, id: u16) -> bool {
        self.entry(id).is_some_and(|entry| entry.kind == 0x001f)
    }

    /// The value of a property; `None` when there is none.
    pub(crate) fn get<R: Read + Seek>(
        &self,
        ndb: &mut Ndb<R>,
        id: u16,
    ) -> Result<Option<Value>, Fault> {
        self.get_up_to(ndb, id, MAX_VALUE)
    }

    /// The value of a property of at most `most` bytes. A larger one is damage of the kind [`Damage::Limit`].
    pub(crate) fn get_up_to<R: Read + Seek>(
        &self,
        ndb: &mut Ndb<R>,
        id: u16,
        most: usize,
    ) -> Result<Option<Value>, Fault> {
        let Some(entry) = self.entry(id) else {
            return Ok(None);
        };
        let is_inline = Value::fixed_size(entry.kind).is_some_and(|size| size <= 4);
        let bytes = if is_inline {
            entry.value.to_le_bytes().to_vec()
        } else {
            match place_of(entry.value) {
                None => Vec::new(),
                Some(Place::Heap(hid)) => {
                    let item = self.heap.item(ndb, hid)?;
                    ndb.charge(item.len())?;
                    item.to_vec()
                }
                Some(Place::Node(nid)) => read_node(ndb, self.sub, nid, most)?,
            }
        };
        let is_empty = bytes.is_empty();
        match Value::read(entry.kind, bytes) {
            Some(value) => Ok(Some(value)),
            None if is_empty => Ok(None),
            None => Err(Damage::Heap.into()),
        }
    }

    /// Gives the bytes of a property to `take`, however many there are up to `most`; how many they were, and what
    /// kept them from being whole. `None` when there is no such property.
    pub(crate) fn stream<R: Read + Seek>(
        &self,
        ndb: &mut Ndb<R>,
        id: u16,
        most: u64,
        take: &mut dyn FnMut(&[u8]) -> Result<(), Fault>,
    ) -> Result<Option<(u64, Option<Damage>)>, Fault> {
        let Some(entry) = self.entry(id) else {
            return Ok(None);
        };
        let nid = match (entry.kind, place_of(entry.value)) {
            // Bytes in a node of their own, or an object that is one.
            (0x000d, Some(Place::Heap(hid))) => {
                let object = self.heap.item(ndb, hid)?;
                u32_at(&object, 0).ok_or(Damage::Heap)?
            }
            (_, Some(Place::Node(nid))) => nid,
            (_, Some(Place::Heap(hid))) => {
                let item = self.heap.item(ndb, hid)?;
                ndb.charge(item.len())?;
                take(&item)?;
                return Ok(Some((item.len() as u64, None)));
            }
            (_, None) => return Ok(Some((0, None))),
        };
        match ndb.sub_node(self.sub, nid)? {
            Some(node) => ndb.stream(node.data, most, take).map(Some),
            None => Err(Damage::MissingNode.into()),
        }
    }
}

/// The data of a node inside `sub`, whole.
pub(super) fn read_node<R: Read + Seek>(
    ndb: &mut Ndb<R>,
    sub: u64,
    nid: u32,
    most: usize,
) -> Result<Vec<u8>, Fault> {
    let node = ndb.sub_node(sub, nid)?.ok_or(Damage::MissingNode)?;
    match ndb.data(node.data, most)? {
        (bytes, None) => Ok(bytes),
        (_, Some(damage)) => Err(damage.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_by_their_type() {
        let read = |kind, bytes: &[u8]| Value::read(kind, bytes.to_vec());
        assert_eq!(read(2, &[0xff, 0xff]), Some(Value::Number(-1)));
        assert_eq!(read(3, &[1, 0, 0, 0]), Some(Value::Number(1)));
        assert_eq!(
            read(0x14, &[2, 0, 0, 0, 0, 0, 0, 0]),
            Some(Value::Number(2))
        );
        assert_eq!(read(0xb, &[1]), Some(Value::Yes(true)));
        assert_eq!(read(0x40, &[3, 0, 0, 0, 0, 0, 0, 0]), Some(Value::Time(3)));
        assert_eq!(read(0x1e, b"a"), Some(Value::Text8(b"a".to_vec())));
        assert_eq!(read(0x1f, b"a\0"), Some(Value::Text16(b"a\0".to_vec())));
        assert_eq!(read(0x102, b"a"), Some(Value::Bytes(b"a".to_vec())));
        let one = [&[1, 0, 0, 0, 8, 0, 0, 0][..], b"a\0"].concat();
        let texts = |text| Some(Value::ManyTexts(vec![text]));
        assert_eq!(read(0x101f, &one), texts(Value::Text16(b"a\0".to_vec())));
        assert_eq!(read(0x101e, &one), texts(Value::Text8(b"a\0".to_vec())));
        assert_eq!(read(0xd, &[5, 0, 0, 0, 9, 0, 0, 0]), Some(Value::Object(5)));
        assert_eq!(read(0x48, &[0; 16]), Some(Value::Other));
        // Too short.
        for kind in [2, 3, 0x14, 0xb, 0x40, 0xd, 0x1102, 0x101e, 0x101f] {
            assert_eq!(read(kind, &[]), None);
        }
    }

    #[test]
    fn several_values_do_not_overlap() {
        let two = [2, 0, 0, 0, 12, 0, 0, 0, 13, 0, 0, 0, b'a', b'b', b'c'];
        assert_eq!(many(&two), Some(vec![b"a".to_vec(), b"bc".to_vec()]));
        assert_eq!(many(&[0; 4]), Some(Vec::new()));
        // More than there can be, a start past the end, an end before its start, no start.
        assert_eq!(many(&[9, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(many(&[1, 0, 0, 0, 99, 0, 0, 0]), None);
        let mut turned = two;
        turned[4] = 14;
        assert_eq!(many(&turned), None);
        assert_eq!(many(&[1, 0, 0]), None);
    }
}
