//! Named properties ([MS-PST] 2.4.7): which number this file gave to a name.

use std::io::{Read, Seek};

use crate::entry_id::string_at;
use crate::error::Fault;
use crate::ltp::Props;
use crate::ndb::{Ndb, u16_at, u32_at};

/// The node that holds the names.
const NAMES: u32 = 0x61;
/// The property with the groups, the one with the entries and the one with the names.
const GROUPS: u16 = 2;
const ENTRIES: u16 = 3;
const STRINGS: u16 = 4;

/// `PS_INTERNET_HEADERS`: header fields of the message as it came.
pub(crate) const INTERNET_HEADERS: [u8; 16] = [
    0x86, 0x03, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// The number of the property called `name` in `group`; `None` when the file has none.
pub(crate) fn number_of<R: Read + Seek>(
    ndb: &mut Ndb<R>,
    group: &[u8; 16],
    name: &str,
) -> Result<Option<u16>, Fault> {
    let Some(node) = ndb.node(NAMES)? else {
        return Ok(None);
    };
    let props = Props::open(ndb, node.node)?;
    let mut stream = |id| {
        let value = props.get(ndb, id)?;
        Ok::<_, Fault>(value.and_then(crate::ltp::Value::bytes).unwrap_or_default())
    };
    let (groups, entries, strings) = (stream(GROUPS)?, stream(ENTRIES)?, stream(STRINGS)?);
    Ok(find(&groups, &entries, &strings, group, name))
}

fn find(
    groups: &[u8],
    entries: &[u8],
    strings: &[u8],
    group: &[u8; 16],
    name: &str,
) -> Option<u16> {
    // The first three groups are always the same and not in the stream.
    let wanted = groups
        .as_chunks::<16>()
        .0
        .iter()
        .position(|own| own == group)?
        + 3;
    entries.as_chunks::<8>().0.iter().find_map(|entry| {
        let (at, kind, index) = (u32_at(entry, 0)?, u16_at(entry, 4)?, u16_at(entry, 6)?);
        let is_text = kind & 1 == 1;
        if !is_text || usize::from(kind >> 1) != wanted {
            return None;
        }
        string_at(strings, at as usize)
            .filter(|own| own.eq_ignore_ascii_case(name))
            .and_then(|_| 0x8000_u16.checked_add(index))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_found_in_its_group() {
        let groups = [[1; 16], INTERNET_HEADERS].concat();
        let strings = b"\x02\0\0\0a\0\0\0\x02\0\0\0b\0";
        let entry = |at: u8, group: u8, is_text: u8, index: u8| {
            [at, 0, 0, 0, group << 1 | is_text, 0, index, 0]
        };
        let entries = [
            entry(8, 3, 1, 0),
            entry(8, 4, 0, 1),
            entry(0, 4, 1, 2),
            entry(99, 4, 1, 3),
            entry(8, 4, 1, 4),
        ]
        .concat();
        let find = |group, name| find(&groups, &entries, strings, group, name);
        assert_eq!(find(&INTERNET_HEADERS, "B"), Some(0x8004));
        assert_eq!(find(&INTERNET_HEADERS, "a"), Some(0x8002));
        assert_eq!(find(&[1; 16], "b"), Some(0x8000));
        assert_eq!(find(&INTERNET_HEADERS, "c"), None);
        assert_eq!(find(&[2; 16], "b"), None);
    }
}
