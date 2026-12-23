//! Entry ids: how one thing in a store names another ([MS-PST] 2.4.3.2), and how a person is named who is in
//! no address book ([MS-OXCDATA] 2.2.5.1).

use crate::ndb::{u16_at, u32_at};
use crate::text::decode;

/// What marks a person in no address book.
const ONE_OFF: [u8; 16] = [
    0x81, 0x2b, 0x1f, 0xa4, 0xbe, 0xa3, 0x10, 0x19, 0x9d, 0x6e, 0x00, 0xdd, 0x01, 0x0f, 0x54, 0x02,
];

/// What marks somebody in the directory of an Exchange server ([MS-OXCDATA] 2.2.5.2).
const DIRECTORY: [u8; 16] = [
    0xdc, 0xa7, 0x40, 0xc8, 0xc0, 0x42, 0x10, 0x1a, 0xb4, 0xb9, 0x08, 0x00, 0x2b, 0x2f, 0xe1, 0x82,
];

/// The node an id of this store names.
pub(crate) fn node_of(id: &[u8]) -> Option<u32> {
    // Flags, the number of the store, the node.
    if id.len() == 24 { u32_at(id, 20) } else { None }
}

/// The name in the id of a person, or their place in a directory, and the address when it is one of the internet.
pub(crate) fn person_of(id: &[u8], page: Option<u32>) -> Option<(String, Option<String>)> {
    if id.get(4..20)? == DIRECTORY {
        // Version, type, and the place up to a zero.
        let place = id.get(28..)?.split(|byte| *byte == 0).next()?;
        return Some((String::from_utf8_lossy(place).into_owned(), None));
    }
    if id.get(4..20)? != ONE_OFF {
        return None;
    }
    let is_wide = id.get(23)? & 0x80 != 0;
    let mut rest = id.get(24..)?;
    let mut next = || {
        if is_wide {
            let units = rest.as_chunks::<2>().0;
            let length = units.iter().position(|unit| *unit == [0, 0])?;
            let text = units[..length].iter().map(|unit| u16::from_le_bytes(*unit));
            let text = char::decode_utf16(text)
                .map(|found| found.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect::<String>();
            rest = &rest[length * 2 + 2..];
            Some(text)
        } else {
            let length = rest.iter().position(|byte| *byte == 0)?;
            let text = decode(&rest[..length], page);
            rest = &rest[length + 1..];
            Some(text)
        }
    };
    let (name, kind, address) = (next()?, next()?, next()?);
    let is_internet = kind.eq_ignore_ascii_case("SMTP");
    Some((name, is_internet.then_some(address)))
}

/// The ids in a list of them (`FlatEntryList`, [MS-OXCDATA] 2.3.3).
pub(crate) fn list(bytes: &[u8]) -> Vec<&[u8]> {
    let mut ids = Vec::new();
    let mut at = 8;
    while let Some(id) = u32_at(bytes, at)
        .and_then(|size| bytes.get(at + 4..(at + 4).checked_add(size as usize)?))
        .filter(|id| !id.is_empty())
    {
        ids.push(id);
        // Each begins at a multiple of four.
        at += 4 + id.len().next_multiple_of(4);
    }
    ids
}

/// The name of a named property at a place of the stream that holds them ([MS-PST] 2.4.7.4).
pub(crate) fn string_at(strings: &[u8], at: usize) -> Option<String> {
    let length = u32_at(strings, at)? as usize;
    let text = strings.get(at + 4..(at + 4).checked_add(length)?)?;
    let units = (0..text.len() / 2).filter_map(|index| u16_at(text, index * 2));
    Some(
        char::decode_utf16(units)
            .map(|found| found.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(is_wide: bool, kind: &str) -> Vec<u8> {
        let mut id = vec![0; 4];
        id.extend(ONE_OFF);
        id.extend([0, 0, 1, if is_wide { 0x90 } else { 0x10 }]);
        for text in ["Mära", kind, "mara@example.com"] {
            if is_wide {
                id.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
            } else {
                id.extend(text.chars().map(|c| u8::try_from(c).unwrap()).chain([0]));
            }
        }
        id
    }

    #[test]
    fn a_person_in_an_id() {
        let mara = Some(("Mära".to_owned(), Some("mara@example.com".to_owned())));
        for is_wide in [true, false] {
            let id = person(is_wide, "SMTP");
            assert_eq!(person_of(&id, Some(1252)), mara);
            for end in 0..id.len() {
                assert_eq!(person_of(&id[..end], None), None);
            }
            let inside = person_of(&person(is_wide, "EX"), Some(1252));
            assert_eq!(inside, Some(("Mära".to_owned(), None)));
        }
        let place = b"/o=Example/cn=mara";
        let mut id = [
            &[0; 4][..],
            &DIRECTORY,
            &[1, 0, 0, 0, 0, 0, 0, 0],
            place,
            &[0],
        ]
        .concat();
        let expected = Some(("/o=Example/cn=mara".to_owned(), None));
        assert_eq!(person_of(&id, None), expected);
        id.pop();
        assert_eq!(person_of(&id, None), expected);
        assert_eq!(person_of(&id[..25], None), None);
        assert_eq!(person_of(&[0; 40], None), None);
    }

    #[test]
    fn ids_in_a_list() {
        let list_of = [
            2, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 1, 2, 3, 4, 5, 0, 0, 0, 1, 0, 0, 0, 9,
        ];
        assert_eq!(list(&list_of), [&[1, 2, 3, 4, 5][..], &[9]]);
        assert_eq!(list(&list_of[..16]), [&[0_u8; 0]; 0]);
        assert_eq!(list(&[]), [&[0_u8; 0]; 0]);
        assert_eq!(list(&[0xff; 12]), [&[0_u8; 0]; 0]);
    }

    #[test]
    fn a_node_in_an_id() {
        let mut id = [0; 24];
        id[20..].copy_from_slice(&0x8022_u32.to_le_bytes());
        assert_eq!(node_of(&id), Some(0x8022));
        assert_eq!(node_of(&id[..23]), None);
    }

    #[test]
    fn a_name_in_a_stream() {
        assert_eq!(
            string_at(&[4, 0, 0, 0, b'a', 0, b'b', 0], 0).as_deref(),
            Some("ab")
        );
        assert_eq!(string_at(&[9, 0, 0, 0, b'a', 0], 0), None);
        assert_eq!(string_at(&[9, 0], 0), None);
    }
}
