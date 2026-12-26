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

/// The groups of the properties of appointments, meetings, contacts, and of what all items have ([MS-OXPROPS] 1.3.2).
pub(crate) const APPOINTMENT: [u8; 16] = outlook(0x02);
pub(crate) const ADDRESS: [u8; 16] = outlook(0x04);
pub(crate) const COMMON: [u8; 16] = outlook(0x08);
pub(crate) const MEETING: [u8; 16] = [
    0x90, 0xda, 0xd8, 0x6e, 0x0b, 0x45, 0x1b, 0x10, 0x98, 0xda, 0x00, 0xaa, 0x00, 0x3f, 0x13, 0x05,
];
/// `PS_PUBLIC_STRINGS`, which is always there under a number of its own.
pub(crate) const PUBLIC: [u8; 16] = [
    0x29, 0x03, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// `{000620xx-0000-0000-C000-000000000046}`.
const fn outlook(last: u8) -> [u8; 16] {
    let mut group = PUBLIC;
    (group[0], group[1], group[2]) = (last, 0x20, 0x06);
    group
}

/// The names of a file.
#[derive(Debug, Default)]
pub(crate) struct Names {
    groups: Vec<u8>,
    entries: Vec<u8>,
    strings: Vec<u8>,
}

impl Names {
    /// Reads them. A file without any has none.
    pub(crate) fn read<R: Read + Seek>(ndb: &mut Ndb<R>) -> Result<Self, Fault> {
        let Some(node) = ndb.node(NAMES)? else {
            return Ok(Self::default());
        };
        let props = Props::open(ndb, node.node)?;
        let mut stream = |id| {
            let value = props.get(ndb, id)?;
            Ok::<_, Fault>(value.and_then(crate::ltp::Value::bytes).unwrap_or_default())
        };
        Ok(Self {
            groups: stream(GROUPS)?,
            entries: stream(ENTRIES)?,
            strings: stream(STRINGS)?,
        })
    }

    /// The number of the property called `name` in `group`; `None` when the file has none.
    pub(crate) fn text(&self, group: &[u8; 16], name: &str) -> Option<u16> {
        self.find(group, |is_text, at| {
            // Half a million entries can point at the same megabytes: only what is as long as the name is read.
            is_text
                && u32_at(&self.strings, at as usize)
                    .is_some_and(|length| length as usize / 2 == name.encode_utf16().count())
                && string_at(&self.strings, at as usize)
                    .is_some_and(|own| own.eq_ignore_ascii_case(name))
        })
    }

    /// The number of the property with the long id `name` in `group`.
    pub(crate) fn number(&self, group: &[u8; 16], name: u32) -> Option<u16> {
        self.find(group, |is_text, own| !is_text && own == name)
    }

    fn find(&self, group: &[u8; 16], is_it: impl Fn(bool, u32) -> bool) -> Option<u16> {
        // The first three groups are always the same and not in the stream.
        let wanted = if *group == PUBLIC {
            2
        } else {
            let groups = self.groups.as_chunks::<16>().0;
            groups.iter().position(|own| own == group)? + 3
        };
        self.entries.as_chunks::<8>().0.iter().find_map(|entry| {
            let (at, kind, index) = (u32_at(entry, 0)?, u16_at(entry, 4)?, u16_at(entry, 6)?);
            if usize::from(kind >> 1) != wanted || !is_it(kind & 1 == 1, at) {
                return None;
            }
            0x8000_u16.checked_add(index)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_public_group_has_a_number_of_its_own() {
        let names = Names {
            entries: vec![0, 0, 0, 0, 2 << 1 | 1, 0, 7, 0],
            strings: b"\x02\0\0\0a\0".to_vec(),
            groups: Vec::new(),
        };
        assert_eq!(names.text(&PUBLIC, "A"), Some(0x8007));
        let first = u32::from_le_bytes([APPOINTMENT[0], APPOINTMENT[1], APPOINTMENT[2], 0]);
        assert_eq!(first, 0x0006_2002);
    }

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
        let names = Names {
            groups,
            entries,
            strings: strings.to_vec(),
        };
        let find = |group, name| names.text(group, name);
        assert_eq!(find(&INTERNET_HEADERS, "bb"), None);
        assert_eq!(find(&INTERNET_HEADERS, "B"), Some(0x8004));
        assert_eq!(find(&INTERNET_HEADERS, "a"), Some(0x8002));
        assert_eq!(find(&[1; 16], "b"), Some(0x8000));
        assert_eq!(find(&INTERNET_HEADERS, "c"), None);
        assert_eq!(find(&[2; 16], "b"), None);
        // The second is no text but a number, and only that.
        assert_eq!(names.number(&INTERNET_HEADERS, 8), Some(0x8001));
        assert_eq!(names.number(&INTERNET_HEADERS, 0), None);
        assert_eq!(names.number(&[1; 16], 8), None);
    }
}
